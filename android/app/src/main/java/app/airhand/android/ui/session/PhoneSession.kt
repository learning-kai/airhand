package app.airhand.android.ui.session

import android.content.res.Configuration
import app.airhand.android.core.PathKind
import app.airhand.android.ui.hudPathLabelRes
import app.airhand.android.ui.pathLabelRes
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.OpenInNew
import androidx.compose.material.icons.outlined.Bedtime
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.ExpandLess
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.automirrored.outlined.HelpOutline
import androidx.compose.material.icons.outlined.HighQuality
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.KeyboardCommandKey
import androidx.compose.material.icons.outlined.KeyboardHide
import androidx.compose.material.icons.outlined.LinkOff
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.LockOpen
import androidx.compose.material.icons.outlined.Mouse
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material.icons.outlined.PhotoCamera
import androidx.compose.material.icons.outlined.PhotoLibrary
import androidx.compose.material.icons.outlined.PictureInPictureAlt
import androidx.compose.material.icons.outlined.PowerSettingsNew
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.Bolt
import androidx.compose.material.icons.outlined.RestartAlt
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.SportsEsports
import androidx.compose.material.icons.outlined.StayCurrentLandscape
import androidx.compose.material.icons.outlined.StayCurrentPortrait
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material.icons.outlined.TouchApp
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.outlined.UploadFile
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.automirrored.outlined.VolumeOff
import androidx.compose.material.icons.automirrored.outlined.VolumeUp
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.TextButton
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import app.airhand.android.ui.YunshuSwitch
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import app.airhand.android.AirhandApp
import app.airhand.android.BuildConfig
import app.airhand.android.R
import app.airhand.android.controller.RemoteSession
import app.airhand.android.controller.VideoDecoder
import app.airhand.android.core.AirhandInvite
import app.airhand.android.core.ClipFiles
import app.airhand.android.core.Code
import app.airhand.android.core.Codec
import app.airhand.android.core.ExtendState
import app.airhand.android.core.OsKind
import app.airhand.android.core.Preset
import app.airhand.android.core.PrivacyState
import app.airhand.android.core.QrInvite
import app.airhand.android.core.SystemAction
import app.airhand.android.core.TransferHistory
import app.airhand.android.core.VirtualDisplaySpec
import app.airhand.android.data.ScaleMode
import app.airhand.android.data.SessionMenuStyle
import app.airhand.android.data.Settings
import app.airhand.android.data.TouchMode
import app.airhand.android.data.UnlockMethod
import app.airhand.android.data.WheelMode
import app.airhand.android.ui.AutoKeyboardChoice
import app.airhand.android.ui.ConfirmDialog
import app.airhand.android.ui.KeyRemapSection
import app.airhand.android.ui.Messages
import app.airhand.android.ui.OsAvatar
import app.airhand.android.ui.QrScannerActivity
import app.airhand.android.ui.ScanDropRoomDialog
import app.airhand.android.ui.phone.TransferRecordCard
import app.airhand.android.ui.phone.DesktopUnlockDialog
import app.airhand.android.ui.phone.QualityDeck
import app.airhand.android.ui.phone.wheelModeDesc
import app.airhand.android.ui.phone.wheelModeName
import app.airhand.android.ui.snapPercent
import app.airhand.android.ui.theme.Brand
import app.airhand.android.ui.theme.LocalAirhandDark
import java.util.Locale
import kotlin.math.ln
import kotlin.math.pow
import kotlin.math.roundToInt

private enum class UiMode { TRACKPAD, TOUCH }
private enum class MouseOverlay { OFF, EXPANDED, COLLAPSED }
private enum class KeyboardMode { SYSTEM, VIRTUAL }
private data class SessionKeyboard(val mode: KeyboardMode, val automatic: Boolean)

/** 实际的手势方式："触屏"在对方是手机时是直通，对方能接收多点触摸时每个手指都传过去 */
private fun gestureMode(m: UiMode, os: OsKind, touch: Boolean) = when {
    m == UiMode.TRACKPAD -> Gestures.Mode.TRACKPAD
    touch -> Gestures.Mode.MULTITOUCH
    os == OsKind.ANDROID || os == OsKind.IOS -> Gestures.Mode.PASSTHROUGH
    else -> Gestures.Mode.TOUCH
}

private fun initialMode(setting: TouchMode, os: OsKind) = when (setting) {
    TouchMode.TRACKPAD -> UiMode.TRACKPAD
    TouchMode.TOUCH -> UiMode.TOUCH
    TouchMode.AUTO -> if (os == OsKind.ANDROID || os == OsKind.IOS) UiMode.TOUCH else UiMode.TRACKPAD
}

private enum class Page { MAIN, DISPLAY_AUDIO, MOUSE_TOUCH, KEYBOARD, ON_SCREEN_KEYS, DROP, POWER, HELP }

/**
 * 手机上的远程画面。
 *
 * 画面占满屏幕，只有一个可以拖动的小圆钮（点开是菜单），尽量不挡画面。
 * 打开键盘时上面多一排特殊键（Esc、Tab、Ctrl、方向键……）。画面不缩小：键盘上面放得下就挪到键盘上面，
 * 放不下（横屏、对方是竖着的手机）就跟着光标挪，光标所在的地方一直在键盘上面（[RemoteView.setKeyboardInset]）。
 * 控制手机时底部有返回 / 主页 / 最近任务三个键。第一次使用某种操作方式时先说明手势。
 * 控制电脑时可以在画面上叠一层游戏按键（菜单 → 屏幕按键，见 [GameControls]），编辑方案时盖上 [GameEditOverlay]。
 * 设置里打开状态信息时画面上方显示它（[StatsHud]）。
 * 横屏还是竖屏：默认跟着手机的方向，设置里关掉自动旋转则跟着对方画面走，菜单里都可以换
 * （[landscape] 是现在的方向，[onRotate] 换到另一个方向，见 [SessionActivity]）。
 */
@OptIn(ExperimentalLayoutApi::class, ExperimentalMaterial3Api::class)
@Composable
fun PhoneSession(
    session: RemoteSession,
    view: RemoteView,
    kb: KeyboardController,
    landscape: Boolean,
    inPip: Boolean = false,
    displayHz: Float = 0f,
    onRotate: () -> Unit,
    onPinScreen: () -> Unit,
    onSuspend: () -> Unit = {},
    onExit: () -> Unit,
) {
    val app = AirhandApp.instance
    val settings by app.settings.flow.collectAsState()
    val video by session.videoSize.collectAsState()
    val hello by session.hello.collectAsState()
    val phase by session.phase.collectAsState()
    val frameReady by session.frameReady.collectAsState()
    val live = phase == RemoteSession.Phase.Live && frameReady
    var controlsStarted by remember { mutableStateOf(false) }
    val shouldMountControls = phase == RemoteSession.Phase.Live || controlsStarted
    LaunchedEffect(phase) { if (phase == RemoteSession.Phase.Live) controlsStarted = true }
    LaunchedEffect(video) { video?.let { view.setVideoSize(it.first, it.second) } }

    val navBar = if (!inPip && live && settings.navKeys && !WindowInsets.isImeVisible &&
        hello?.actions?.any { it in androidNavActions } == true
    ) 48.dp else 0.dp

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        // 首帧需要已挂载的 Surface；进入 Live 后在遮罩背后预挂载控件树，消除揭幕瞬间的 UI 主线程尖刺
        AndroidView(factory = { view }, modifier = Modifier.fillMaxSize().padding(bottom = navBar))
        val covered = SessionStatus(session, big = false, onExit = onExit)
        if (shouldMountControls) {
            PhoneSessionControls(
                session, view, kb, landscape, inPip, displayHz, live, covered,
                onRotate, onPinScreen, onSuspend, onExit,
            )
        }
        if (live && !covered && !inPip && !settings.gestureGuideSeen) {
            Surface(
                shape = RoundedCornerShape(20.dp),
                color = Color(0xEE111827),
                modifier = Modifier
                    .align(Alignment.Center)
                    .padding(horizontal = 24.dp)
                    .widthIn(max = 360.dp),
            ) {
                Column(
                    Modifier.padding(20.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Text(
                        "快速上手指南",
                        style = MaterialTheme.typography.titleMedium,
                        color = Color.White,
                    )
                    Text(
                        "1. 单指点击/拖动控制鼠标，双指上下滑动滚轮，双指捏合缩放画面",
                        style = MaterialTheme.typography.bodySmall,
                        color = Color(0xFFE5E7EB),
                    )
                    Text(
                        "2. 点击侧边悬浮按钮可随时呼出键盘、传文件、切换触控模式或退出副屏",
                        style = MaterialTheme.typography.bodySmall,
                        color = Color(0xFFE5E7EB),
                    )
                    Text(
                        "3. 默认已静音对方电脑扬声器，防止在宿舍或办公室外放声音",
                        style = MaterialTheme.typography.bodySmall,
                        color = Color(0xFFE5E7EB),
                    )
                    Spacer(Modifier.height(4.dp))
                    Button(
                        onClick = { app.updateSettings { it.copy(gestureGuideSeen = true) } },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("知道了，开始使用")
                    }
                }
            }
        }
        if (!inPip && (!shouldMountControls || covered)) {
            BackHandler(onBack = onExit)
        }
    }
}

private val androidNavActions = listOf(SystemAction.BACK, SystemAction.HOME, SystemAction.RECENTS)

@OptIn(ExperimentalLayoutApi::class, ExperimentalMaterial3Api::class)
@Composable
private fun PhoneSessionControls(
    session: RemoteSession,
    view: RemoteView,
    kb: KeyboardController,
    landscape: Boolean,
    inPip: Boolean,
    displayHz: Float,
    live: Boolean,
    covered: Boolean,
    onRotate: () -> Unit,
    onPinScreen: () -> Unit,
    onSuspend: () -> Unit,
    onExit: () -> Unit,
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val settings by app.settings.flow.collectAsState()
    val cursor by session.cursor.collectAsState()
    val hello by session.hello.collectAsState()
    val hostOs by session.hostOs.collectAsState()
    val name by session.hostName.collectAsState()
    val notices by session.notices.collectAsState()
    val audioError by session.audioError.collectAsState()
    val privacy by session.privacyState.collectAsState()
    val privacyDetail by session.privacyDetail.collectAsState()
    val extend by session.extendState.collectAsState()
    val extendDetail by session.extendDetail.collectAsState()
    val hostLocked by session.hostLocked.collectAsState()
    val unlockBusy by session.unlockBusy.collectAsState()
    val devices by app.devices.flow.collectAsState()
    val vaultRev by app.unlockVault.revision.collectAsState()
    val sessionHostKey = session.currentHostKey()
    val savedDevice = devices.firstOrNull { it.code == session.code }
        ?: sessionHostKey?.let { hk -> devices.firstOrNull { it.hostKey?.equals(hk, ignoreCase = true) == true } }
    val hasUnlockCred = remember(vaultRev, savedDevice?.code, savedDevice?.hostKey, sessionHostKey, session.code) {
        session.hasSavedUnlock()
    }
    var unlockDialog by remember { mutableStateOf(false) }
    // 连上之后以对方报告的平台为准
    val os = hello?.platform?.takeIf { it != OsKind.UNKNOWN } ?: OsKind.of(hostOs)
    val touch = hello?.touch == true
    val actions = hello?.actions ?: emptyList()

    var mode by remember(session, os, settings.touchMode) { mutableStateOf(initialMode(settings.touchMode, os)) }
    var collapsedPosition by remember(session) { mutableStateOf<IntOffset?>(null) }
    var menu by remember { mutableStateOf(false) }
    var page by remember { mutableStateOf(Page.MAIN) }
    var confirmExit by remember { mutableStateOf(false) }
    var confirmPower by remember { mutableStateOf<String?>(null) }
    val viewOnlyOn by session.viewOnlyState.collectAsState()
    val powerAllowed = PowerEligibility.canSend(
        os = os,
        paired = savedDevice != null,
        live = live,
        monitorMode = session.monitorMode,
        viewOnly = viewOnlyOn,
        supportsPower = hello?.supportsPower == true,
    )
    var dismissed by remember { mutableStateOf(setOf<String>()) }
    // 防窥模式 / 扩展副屏没能打开：菜单关着时也要让用户知道（关掉提示之后再失败一次时重新显示）
    LaunchedEffect(privacy) { if (privacy != PrivacyState.FAILED) dismissed = dismissed - PRIVACY_NOTICE }
    LaunchedEffect(extend) { if (extend != ExtendState.FAILED) dismissed = dismissed - EXTEND_NOTICE }
    val panelAllowed = live && !covered && !inPip && !viewOnlyOn && !session.monitorMode && os != OsKind.IOS
    var keyboard by remember(session) { mutableStateOf<SessionKeyboard?>(null) }
    val virtualKeyboard = keyboard?.mode == KeyboardMode.VIRTUAL
    val imeRequested = keyboard?.mode == KeyboardMode.SYSTEM
    var keyboardPage by remember(session, keyboard != null) { mutableIntStateOf(0) }
    var panelHeight by remember(virtualKeyboard) { mutableIntStateOf(0) }
    var panelSpeed by remember(session, settings.trackpadSensitivity) { mutableIntStateOf(settings.trackpadSensitivity) }
    var mouse by remember(session, viewOnlyOn) { mutableStateOf(MouseOverlay.OFF) }
    val virtualMouse = mouse == MouseOverlay.EXPANDED
    val gm = gestureMode(if (virtualMouse) UiMode.TRACKPAD else mode, os, touch)
    val inputSpeed = if (virtualMouse) panelSpeed else settings.trackpadSensitivity
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    var resumed by remember(lifecycle) { mutableStateOf(lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) }
    DisposableEffect(lifecycle, session, panelAllowed) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) resumed = true
            if (event == Lifecycle.Event.ON_PAUSE) {
                resumed = false
                keyboard = null
                kb.mods.clear()
                kb.releaseKeys()
                view.gestures.cancel()
            }
        }
        lifecycle.addObserver(observer)
        onDispose { lifecycle.removeObserver(observer) }
    }
    val tipKey = gm.name.lowercase()
    val showTips = live && !virtualMouse && keyboard == null && tipKey !in settings.tipsSeen

    // 游戏按键：只在控制电脑时有（手机那边是触摸，没有键盘可按）
    val games by app.games.flow.collectAsState()
    val gameLayout = games.layoutFor(session.code)
    val gameOn = os != OsKind.ANDROID && os != OsKind.IOS && games.isOn(session.code) && gameLayout != null
    var editor by remember { mutableStateOf<LayoutEditor?>(null) }
    LaunchedEffect(editor) { view.editor = editor }
    DisposableEffect(Unit) { onDispose { view.editor = null } }

    val displays by session.displays.collectAsState()
    val currentDisplay by session.currentDisplay.collectAsState()
    val mouseLock by session.mouseLock.collectAsState()
    LaunchedEffect(cursor) { view.setCursor(cursor) }
    LaunchedEffect(mouseLock) { view.mouseLock = mouseLock }
    LaunchedEffect(settings.localCursor) { view.localCursor = settings.localCursor }
    LaunchedEffect(settings.phoneScale) { view.scaleMode = settings.phoneScale }
    LaunchedEffect(settings.reverseWheel, settings.wheelSpeed, settings.wheelMode, settings.smoothWheel) {
        view.setWheel(settings.reverseWheel, settings.wheelSpeed, settings.wheelMode, settings.smoothWheel)
    }
    LaunchedEffect(settings.touchScrollSpeed, settings.touchScrollFling) {
        view.setTouchScroll(settings.touchScrollSpeed, settings.touchScrollFling)
    }
    LaunchedEffect(
        settings.threeFingerDrag,
        settings.pinchRemoteZoom,
        inputSpeed,
        settings.twoFingerSwipeNav,
        settings.dualEdgePin,
        os,
    ) {
        view.setTrackpad(
            settings.threeFingerDrag,
            settings.pinchRemoteZoom,
            inputSpeed,
            os == OsKind.MAC,
            settings.twoFingerSwipeNav,
            settings.dualEdgePin,
        )
    }
    LaunchedEffect(settings.externalPointerToRemote) {
        view.externalPointerToRemote = settings.externalPointerToRemote
    }
    LaunchedEffect(settings.externalKeyboardToRemote) {
        view.externalKeyboardToRemote = settings.externalKeyboardToRemote
    }
    // 相对移动按对方屏幕的像素换算
    LaunchedEffect(displays, currentDisplay) {
        displays.firstOrNull { it.index == currentDisplay }?.let { view.setRemoteSize(it.width, it.height) }
    }
    LaunchedEffect(gm, virtualMouse, viewOnlyOn) {
        view.gestures.cancel()
        view.gestures.mode = gm
        view.showCursor = !viewOnlyOn && (gm == Gestures.Mode.TRACKPAD || gm == Gestures.Mode.TOUCH)
    }

    // 手动切换键盘只影响本次输入。离开远端输入框时只收起自动打开的键盘。
    val imeVisible = WindowInsets.isImeVisible
    var imeWasVisible by remember(session) { mutableStateOf(false) }
    fun showKeyboard(mode: KeyboardMode, automatic: Boolean = false) {
        if (!panelAllowed) return
        menu = false
        kb.mods.clear()
        keyboard = SessionKeyboard(mode, automatic)
    }
    fun hideKeyboard() {
        keyboard = null
        kb.mods.clear()
    }
    fun toggleMouse() {
        if (!panelAllowed) return
        menu = false
        if (mouse == MouseOverlay.OFF) {
            hideKeyboard()
            mouse = MouseOverlay.EXPANDED
        } else {
            mouse = MouseOverlay.OFF
        }
    }
    LaunchedEffect(panelAllowed) {
        if (!panelAllowed) hideKeyboard()
    }
    LaunchedEffect(imeRequested) { if (imeRequested) view.showKeyboard() else view.hideKeyboard() }
    LaunchedEffect(imeVisible) {
        // 切到虚拟键盘后，系统输入法的收起动画可能才结束。
        if (imeWasVisible && !imeVisible && keyboard?.mode == KeyboardMode.SYSTEM) hideKeyboard()
        imeWasVisible = imeVisible
    }
    val windowFocused = LocalWindowInfo.current.isWindowFocused
    val onTextFocus by rememberUpdatedState<(Boolean) -> Unit> { active ->
        if (!active) {
            if (keyboard?.automatic == true) hideKeyboard()
        } else if (panelAllowed && resumed && windowFocused && !menu && editor == null && !confirmExit &&
            !unlockDialog && !session.viewOnly && settings.autoShowKeyboard && keyboard == null && !imeVisible
        ) {
            val cfg = ctx.resources.configuration
            val hardwareKeyboardActive = settings.externalKeyboardToRemote &&
                cfg.keyboard != Configuration.KEYBOARD_NOKEYS &&
                cfg.hardKeyboardHidden == Configuration.HARDKEYBOARDHIDDEN_NO
            if (!hardwareKeyboardActive) {
                val preferred = if (settings.autoUseVirtualKeyboard) KeyboardMode.VIRTUAL else KeyboardMode.SYSTEM
                showKeyboard(preferred, automatic = true)
            }
        }
    }
    LaunchedEffect(session) {
        session.textInputFocus.collect { onTextFocus(it) }
    }

    // 保持远程画面持有焦点，防止菜单关闭或浮层重组抢走焦点导致外接键盘事件绕行本机输入法 Binder IPC
    LaunchedEffect(live, menu, imeRequested, editor) {
        if (live && !menu && editor == null && !view.hasFocus()) {
            view.requestFocus()
        }
    }

    LaunchedEffect(inPip) {
        if (inPip) {
            hideKeyboard()
            menu = false
            confirmExit = false
            unlockDialog = false
            editor = null
        }
    }

    BackHandler(enabled = !inPip && live && !covered && !menu && editor == null) {
        when {
            keyboard != null -> hideKeyboard()
            virtualMouse && panelAllowed -> mouse = MouseOverlay.COLLAPSED
            else -> confirmExit = true
        }
    }

    val imeBottom = WindowInsets.ime.asPaddingValues().calculateBottomPadding()
    val keysBar = if (imeVisible) (if (landscape) 36.dp else 44.dp) else 0.dp
    val navActions = androidNavActions.filter { it in actions }
    val navBar = if (live && !virtualKeyboard && navActions.isNotEmpty() && settings.navKeys && !imeVisible) 48.dp else 0.dp
    // 画面不跟着键盘缩小：键盘和特殊键挡着多高告诉 RemoteView，它把画面（放不下时是光标所在的地方）挪到键盘上面
    val density = LocalDensity.current
    val imeInsetPx = if (imeVisible) with(density) { (imeBottom + keysBar).toPx() } else panelHeight.toFloat()
    LaunchedEffect(imeInsetPx, landscape) { view.setKeyboardInset(imeInsetPx) }

    Box(Modifier.fillMaxSize()) {
        // 游戏按键：连上了、没盖住、没开键盘（键盘会挡住）、没在编辑时才显示；收起、换方案都先松开按着的键
        val showGame = !virtualMouse && !inPip && gameOn && live && !covered && !imeVisible && editor == null && !virtualKeyboard && !viewOnlyOn
        LaunchedEffect(showGame, gameLayout) { view.setGame(if (showGame) gameLayout else null) }

        // 被控端的提示（采集失败、不能操作……）和本机的问题
        val messages = notices.entries.filter { it.key !in dismissed }.map { it.key to Messages.notice(ctx, it.value, os) } +
            listOfNotNull(
                audioError?.let { "localAudio" to ctx.getString(R.string.audio_playback_failed, it) },
                (PRIVACY_NOTICE to ctx.getString(R.string.privacy_failed, privacyDetail ?: "—")).takeIf { privacy == PrivacyState.FAILED },
                (EXTEND_NOTICE to ctx.getString(R.string.extend_failed, extendDetail ?: "—")).takeIf { extend == ExtendState.FAILED },
            ).filter { it.first !in dismissed }
        if (!inPip && editor == null) {
            Column(
                Modifier
                    .align(Alignment.TopCenter)
                    .windowInsetsPadding(WindowInsets.safeDrawing)
                    .padding(top = 6.dp, start = 12.dp, end = 12.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                // 横屏开着键盘时不显示状态信息：本来就没剩多高了
                if (settings.showStats && !covered && !(imeVisible && landscape)) StatsHud(session, displayHz)
                if (viewOnlyOn && live && !covered) {
                    Surface(
                        onClick = {
                            page = Page.MAIN
                            menu = true
                        },
                        shape = RoundedCornerShape(20.dp),
                        color = Color(0xCC92400E),
                        border = BorderStroke(1.dp, Color(0x99F59E0B)),
                    ) {
                        Row(
                            Modifier.padding(horizontal = 12.dp, vertical = 5.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Icon(Icons.Outlined.Visibility, null, tint = Color(0xFFFEF3C7), modifier = Modifier.size(14.dp))
                            Text(
                                stringResource(R.string.view_only_badge),
                                color = Color(0xFFFEF3C7),
                                style = MaterialTheme.typography.labelMedium,
                                fontWeight = FontWeight.SemiBold,
                            )
                        }
                    }
                }
                if (!covered) {
                    messages.forEach { (key, text) ->
                        Box(Modifier.padding(horizontal = 44.dp)) {
                            NoticePill(text) { dismissed = dismissed + key }
                        }
                    }
                }
                if ((os == OsKind.WINDOWS || os == OsKind.MAC) && hostLocked && live && !covered) {
                    DesktopUnlockPill(
                        busy = unlockBusy,
                        hasCredential = hasUnlockCred,
                        onUnlock = { session.unlockNow() },
                        onConfigure = { unlockDialog = true },
                    )
                }
                val incomingFile by ClipFiles.incomingBanner.collectAsState()
                incomingFile?.let { banner ->
                    if (live && !covered) {
                        IncomingFilePill(
                            banner = banner,
                            onAction = {
                                when {
                                    banner.savedUri != null -> {
                                        ClipFiles.dismissIncomingBanner(banner.recordId)
                                        if (!ClipFiles.openUri(ctx, banner.savedUri, banner.mimeType)) {
                                            android.widget.Toast.makeText(ctx, R.string.transfer_cannot_open, android.widget.Toast.LENGTH_SHORT).show()
                                        }
                                    }
                                    banner.offerKey != null -> {
                                        ClipFiles.save(ctx, banner.offerKey, banner.recordId, openAfter = true)
                                    }
                                }
                            },
                            onDismiss = { ClipFiles.dismissIncomingBanner(banner.recordId) },
                        )
                    }
                }
            }
        }

        // 组字中的文字（拼音等），显示在特殊键上方
        val isDark = LocalAirhandDark.current
        if (imeVisible && kb.composing.isNotEmpty()) {
            Surface(
                shape = RoundedCornerShape(10.dp),
                color = Brand.hudBg(isDark),
                border = BorderStroke(1.dp, Brand.hudBorderColor(isDark)),
                shadowElevation = 6.dp,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(bottom = imeBottom + keysBar + 8.dp),
            ) {
                Text(kb.composing, color = Brand.hudTextPrimary(isDark), modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp), fontSize = 18.sp)
            }
        }

        if (panelAllowed && imeVisible && imeRequested) {
            KeysBar(
                kb,
                os,
                compact = landscape,
                onVirtualKeyboard = { showKeyboard(KeyboardMode.VIRTUAL, automatic = keyboard?.automatic == true) },
                onHide = ::hideKeyboard,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(bottom = imeBottom)
                    .height(keysBar),
            )
        } else if (virtualKeyboard && panelAllowed && !imeVisible && !menu && editor == null) {
            VirtualControls(
                session, os, actions,
                page = keyboardPage,
                onPage = { keyboardPage = it },
                onClose = ::hideKeyboard,
                onIme = { showKeyboard(KeyboardMode.SYSTEM, automatic = keyboard?.automatic == true) },
                modifier = Modifier.align(Alignment.BottomCenter).onSizeChanged { panelHeight = it.height },
            )
        } else if (!inPip && navBar > 0.dp) {
            AndroidNavBar(
                navActions,
                { session.system(it) },
                Modifier
                    .align(Alignment.BottomCenter)
                    .height(navBar),
            )
        }

        if (mouse != MouseOverlay.OFF && panelAllowed && resumed && windowFocused &&
            keyboard == null && !menu && editor == null && !imeVisible && !confirmExit && !unlockDialog
        ) {
            val mouseCollapsed = mouse == MouseOverlay.COLLAPSED
            FloatingVirtualMouse(
                session = session,
                view = view,
                speed = panelSpeed,
                onSpeed = { panelSpeed = it },
                collapsed = mouseCollapsed,
                onCollapse = { mouse = if (it) MouseOverlay.COLLAPSED else MouseOverlay.EXPANDED },
                collapsedPosition = collapsedPosition,
                onMoveCollapsed = { collapsedPosition = it },
                modifier = Modifier.fillMaxSize().padding(bottom = navBar)
                    .then(if (mouseCollapsed) Modifier.windowInsetsPadding(WindowInsets.safeDrawing) else Modifier),
            )
        }

        if (!inPip && !covered && editor == null) {
            val audioOn by session.audioOn.collectAsState()
            MenuHandle(
                bottomInset = imeBottom + keysBar + navBar + with(density) { panelHeight.toDp() },
                autoHide = settings.floatingHandleAutoHide,
                opacityPct = settings.floatingHandleOpacity,
                menuOpen = menu,
                audioOn = audioOn,
                showTransferQuick = settings.transferFloatMenu,
                onKeyboard = {
                    if (virtualKeyboard) hideKeyboard() else showKeyboard(KeyboardMode.VIRTUAL)
                },
                mouseEnabled = mouse != MouseOverlay.OFF,
                onMouse = ::toggleMouse,
                allowInput = panelAllowed,
                onToggleAudio = { session.setAudio(!audioOn) },
                onTransfer = {
                    hideKeyboard()
                    page = Page.DROP
                    menu = true
                },
                onOpenMenu = {
                    hideKeyboard()
                    page = Page.MAIN
                    menu = true
                },
            )
        }

        if (!inPip && showTips && !covered) {
            GestureTips(gm, onDone = {
                app.updateSettings { it.copy(tipsSeen = it.tipsSeen + tipKey) }
            })
        } else if (showGame && GAME_TIPS !in settings.tipsSeen) {
            // 第一次打开游戏按键：说明怎么按、空白处怎么转视角、在哪里改
            GameTips(onDone = {
                app.updateSettings { it.copy(tipsSeen = it.tipsSeen + GAME_TIPS) }
            })
        }

        editor?.let { ed ->
            GameEditOverlay(
                ed,
                onCancel = { editor = null },
                onDone = {
                    app.games.save(ed.layout)
                    editor = null
                },
            )
        }
    }

    @Composable
    fun SessionMenuBody() {
        val menuScroll = rememberScrollState()
        BackHandler(enabled = page != Page.MAIN) { page = Page.MAIN }
        LaunchedEffect(page) { menuScroll.scrollTo(0) }
        AnimatedContent(
            targetState = page,
            transitionSpec = {
                val forward = targetState != Page.MAIN
                val enterSlide = slideInHorizontally(tween(220, easing = FastOutSlowInEasing)) {
                    if (forward) it / 8 else -it / 8
                }
                val exitSlide = slideOutHorizontally(tween(160, easing = FastOutSlowInEasing)) {
                    if (forward) -it / 10 else it / 10
                }
                (enterSlide + fadeIn(tween(200))).togetherWith(exitSlide + fadeOut(tween(140)))
            },
            label = "sessionSheetPage",
        ) { activePage ->
            Column(
                Modifier
                    .verticalScroll(menuScroll)
                    .padding(bottom = 20.dp),
            ) {
                when (activePage) {
                    Page.MAIN -> MainMenu(
                        session, name, landscape, gameOn,
                        os = os,
                        powerEnabled = powerAllowed,
                        viewOnlyOn = viewOnlyOn,
                        onToggleViewOnly = {
                            val next = !viewOnlyOn
                            session.setViewOnly(next)
                            android.widget.Toast.makeText(
                                ctx,
                                if (next) R.string.view_only_on else R.string.view_only_off,
                                android.widget.Toast.LENGTH_SHORT,
                            ).show()
                        },
                        onRotate = {
                            menu = false
                            onRotate()
                        },
                        onKeyboard = { showKeyboard(KeyboardMode.SYSTEM) },
                        onVirtualKeyboard = { showKeyboard(KeyboardMode.VIRTUAL) },
                        mouseEnabled = mouse != MouseOverlay.OFF,
                        onMouse = ::toggleMouse,
                        onPage = { page = it },
                        onClose = { menu = false },
                        onSuspend = {
                            menu = false
                            onSuspend()
                        },
                        onDisconnect = {
                            menu = false
                            confirmExit = true
                        },
                    )
                    Page.DISPLAY_AUDIO -> SubPage(stringResource(R.string.cat_display_audio), { page = Page.MAIN }) {
                        VideoCategoryPage(
                            session = session,
                            view = view,
                            os = os,
                            settings = settings,
                            onUpdate = { update -> app.updateSettings(update) },
                            onClose = { menu = false },
                        )
                        MenuSection(stringResource(R.string.cat_audio))
                        AudioCategoryPage(session)
                    }
                    Page.MOUSE_TOUCH -> SubPage(stringResource(R.string.cat_mouse_touch), { page = Page.MAIN }) {
                        MouseTouchCategoryPage(
                            session = session,
                            os = os,
                            mode = mode,
                            settings = settings,
                            onMode = {
                                mode = it
                                if (mouse != MouseOverlay.OFF) mouse = MouseOverlay.OFF
                                menu = false
                            },
                            onUpdate = { update -> app.updateSettings(update) },
                            onPinScreen = {
                                menu = false
                                onPinScreen()
                            },
                        )
                    }
                    Page.KEYBOARD -> SubPage(stringResource(R.string.cat_keyboard), { page = Page.MAIN }) {
                        KeyboardCategoryPage(
                            session = session,
                            os = os,
                            actions = actions,
                            settings = settings,
                            hasUnlockCred = hasUnlockCred,
                            autoUnlock = savedDevice?.autoUnlock == true,
                            onConfigureUnlock = {
                                menu = false
                                unlockDialog = true
                            },
                            onUpdate = { update -> app.updateSettings(update) },
                            onSendCombo = { codes ->
                                kb.chord(codes)
                                menu = false
                            },
                            onSendAction = { a ->
                                session.system(a)
                                menu = false
                            },
                            onClose = { menu = false },
                        )
                    }
                    Page.ON_SCREEN_KEYS -> SubPage(stringResource(R.string.cat_on_screen_keys), { page = Page.MAIN }) {
                        if (os != OsKind.ANDROID && os != OsKind.IOS) {
                            GamePage(
                                session.code,
                                onEdit = { l ->
                                    menu = false
                                    hideKeyboard()
                                    app.games.setDevice(session.code, on = true, layout = l.id)
                                    editor = view.newEditor(l)
                                },
                                onClose = { menu = false },
                            )
                        } else {
                            ToggleRow(
                                title = stringResource(R.string.nav_keys),
                                desc = stringResource(R.string.nav_keys_desc),
                                checked = settings.navKeys,
                            ) { v -> app.updateSettings { it.copy(navKeys = v) } }
                        }
                    }
                    Page.DROP -> SubPage(stringResource(R.string.cat_drop), { page = Page.MAIN }) {
                        DropCategoryPage(session)
                    }
                    Page.POWER -> SubPage(stringResource(R.string.power_menu), { page = Page.MAIN }) {
                        if (powerAllowed) PowerCategoryPage(
                            onSelect = { action ->
                                menu = false
                                if (action == "lock") {
                                    val ok = session.sendPower(action)
                                    val label = ctx.getString(powerLabelRes(action))
                                    val target = name.ifBlank { Code.format(session.code) }
                                    android.widget.Toast.makeText(
                                        ctx,
                                        if (ok) ctx.getString(R.string.power_sent, label, target)
                                        else ctx.getString(R.string.power_failed, label, "not live"),
                                        android.widget.Toast.LENGTH_SHORT,
                                    ).show()
                                } else {
                                    confirmPower = action
                                }
                            },
                        )
                    }
                    Page.HELP -> SubPage(stringResource(R.string.cat_help_info), { page = Page.MAIN }) {
                        SessionInfoSection(session)
                        MenuSection(stringResource(R.string.menu_help))
                        GestureHelp(gm)
                    }
                }
            }
        }
    }

    if (menu) {
        val isDark = LocalAirhandDark.current
        val menuAlpha = (settings.floatingHandleOpacity.coerceIn(Settings.FLOAT_OPACITY_MIN, Settings.FLOAT_OPACITY_MAX) / 100f)
        // 深/浅色模式均保持半透明磨砂通透感，同时随悬浮窗透明度设置平滑调节并保证文字清晰可读
        val panelAlpha = if (isDark) {
            (0.46f + menuAlpha * 0.44f).coerceIn(0.56f, 0.90f)
        } else {
            (0.50f + menuAlpha * 0.40f).coerceIn(0.60f, 0.90f)
        }
        val scrimAlpha = (menuAlpha * 0.36f).coerceIn(0.10f, 0.36f)
        if (settings.sessionMenuStyle == SessionMenuStyle.FLOATING) {
            BackHandler {
                if (page != Page.MAIN) page = Page.MAIN else menu = false
            }
            Box(
                Modifier
                    .fillMaxSize()
                    .background(Color.Black.copy(alpha = scrimAlpha))
                    .clickable(
                        indication = null,
                        interactionSource = remember { MutableInteractionSource() },
                    ) { menu = false }
                    .windowInsetsPadding(WindowInsets.safeDrawing)
                    .padding(horizontal = 16.dp, vertical = 20.dp),
                contentAlignment = Alignment.Center,
            ) {
                Surface(
                    shape = RoundedCornerShape(26.dp),
                    color = MaterialTheme.colorScheme.surfaceContainer.copy(alpha = panelAlpha),
                    border = BorderStroke(1.dp, Brand.sheetBorderColor(isDark)),
                    shadowElevation = 8.dp,
                    modifier = Modifier
                        .widthIn(max = 460.dp)
                        .fillMaxWidth()
                        .clickable(
                            indication = null,
                            interactionSource = remember { MutableInteractionSource() },
                        ) {}
                        .padding(top = 12.dp),
                ) {
                    SessionMenuBody()
                }
            }
        } else {
            val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
            ModalBottomSheet(
                onDismissRequest = { menu = false },
                sheetState = sheet,
                shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
                containerColor = MaterialTheme.colorScheme.surfaceContainer.copy(alpha = panelAlpha),
                scrimColor = Color.Black.copy(alpha = scrimAlpha),
                dragHandle = {
                    BottomSheetDefaults.DragHandle(
                        width = 38.dp,
                        height = 4.dp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.35f),
                    )
                },
            ) {
                SessionMenuBody()
            }
        }
    }

    if (confirmExit) {
        AlertDialog(
            onDismissRequest = { confirmExit = false },
            title = { Text(stringResource(R.string.disconnect_title)) },
            text = {
                Text(
                    "${stringResource(R.string.disconnect_text, name.ifBlank { Code.format(session.code) })}\n\n也可选择「暂时挂起」，保持后台连接并随时点击浮窗快速恢复画面。",
                )
            },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(
                        onClick = {
                            confirmExit = false
                            onSuspend()
                        },
                    ) {
                        Text("暂时挂起")
                    }
                    Button(
                        onClick = {
                            confirmExit = false
                            onExit()
                        },
                        colors = ButtonDefaults.buttonColors(
                            containerColor = MaterialTheme.colorScheme.error,
                            contentColor = MaterialTheme.colorScheme.onError,
                        ),
                    ) {
                        Text(stringResource(R.string.disconnect))
                    }
                }
            },
            dismissButton = {
                TextButton(onClick = { confirmExit = false }) {
                    Text(stringResource(R.string.cancel))
                }
            },
        )
    }

    confirmPower?.let { action ->
        val label = stringResource(powerLabelRes(action))
        val target = name.ifBlank { Code.format(session.code) }
        ConfirmDialog(
            title = stringResource(R.string.power_confirm_title, label),
            text = stringResource(R.string.power_confirm_body, label, target),
            confirm = label,
            destructive = true,
            onDismiss = { confirmPower = null },
            onConfirm = {
                confirmPower = null
                val ok = session.sendPower(action)
                android.widget.Toast.makeText(
                    ctx,
                    if (ok) ctx.getString(R.string.power_sent, label, target)
                    else ctx.getString(R.string.power_failed, label, "not live"),
                    android.widget.Toast.LENGTH_SHORT,
                ).show()
            },
        )
    }

    if (unlockDialog) {
        val unlockCode = session.effectiveUnlockCode()
        DesktopUnlockDialog(
            code = unlockCode,
            mac = os == OsKind.MAC,
            deviceTitle = name.ifBlank { Code.format(unlockCode) },
            hostKey = session.currentHostKey(),
            initialAutoUnlock = savedDevice?.autoUnlock == true,
            initialAutoSubmit = savedDevice?.unlockAutoSubmit ?: true,
            initialMethod = savedDevice?.unlockMethod ?: UnlockMethod.AUTO,
            hasSavedCredential = hasUnlockCred,
            onDismiss = { unlockDialog = false },
            onSaved = { _, _ ->
                android.widget.Toast.makeText(ctx, R.string.win_unlock_saved, android.widget.Toast.LENGTH_SHORT).show()
            },
        )
    }
}

@Composable
private fun DesktopUnlockPill(
    busy: Boolean,
    hasCredential: Boolean,
    onUnlock: () -> Unit,
    onConfigure: () -> Unit,
) {
    val isDark = LocalAirhandDark.current
    val pillShape = RoundedCornerShape(24.dp)
    Surface(
        shape = pillShape,
        color = Brand.hudBg(isDark),
        border = BorderStroke(1.dp, if (isDark) Brand.accent.copy(alpha = 0.5f) else MaterialTheme.colorScheme.primary.copy(alpha = 0.35f)),
        shadowElevation = 10.dp,
    ) {
        Row(
            Modifier.padding(start = 14.dp, end = 6.dp, top = 5.dp, bottom = 5.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                Modifier
                    .clip(RoundedCornerShape(16.dp))
                    .clickable(enabled = !busy) {
                        if (hasCredential) onUnlock() else onConfigure()
                    }
                    .padding(horizontal = 4.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                if (busy) {
                    CircularProgressIndicator(
                        Modifier.size(16.dp),
                        strokeWidth = 2.dp,
                        color = MaterialTheme.colorScheme.primary,
                    )
                } else {
                    Box(
                        Modifier
                            .size(24.dp)
                            .clip(CircleShape)
                            .background(MaterialTheme.colorScheme.primary.copy(alpha = if (isDark) 0.22f else 0.12f)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            Icons.Outlined.LockOpen,
                            contentDescription = null,
                            tint = if (isDark) Color(0xFFDDE4FF) else MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(14.dp),
                        )
                    }
                }
                Text(
                    stringResource(
                        when {
                            busy -> R.string.win_unlock_unlocking
                            hasCredential -> R.string.win_unlock_now
                            else -> R.string.win_unlock_setup
                        },
                    ),
                    color = Brand.hudTextPrimary(isDark),
                    style = MaterialTheme.typography.labelLarge,
                )
            }
            if (hasCredential && !busy) {
                IconButton(onClick = onConfigure, modifier = Modifier.size(28.dp)) {
                    Icon(
                        Icons.Outlined.Settings,
                        contentDescription = stringResource(R.string.win_unlock_settings),
                        tint = Brand.hudTextSecondary(isDark),
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun IncomingFilePill(
    banner: ClipFiles.IncomingBanner,
    onAction: () -> Unit,
    onDismiss: () -> Unit,
) {
    val isDark = LocalAirhandDark.current
    val cyanTint = if (isDark) Brand.c3 else MaterialTheme.colorScheme.secondary
    Surface(
        shape = RoundedCornerShape(24.dp),
        color = Brand.hudBg(isDark),
        border = BorderStroke(1.dp, cyanTint.copy(alpha = if (isDark) 0.48f else 0.35f)),
        shadowElevation = 10.dp,
    ) {
        Row(
            Modifier.padding(start = 10.dp, end = 6.dp, top = 5.dp, bottom = 5.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box(
                Modifier
                    .size(26.dp)
                    .clip(CircleShape)
                    .background(cyanTint.copy(alpha = if (isDark) 0.18f else 0.12f)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    if (banner.savedUri != null) Icons.AutoMirrored.Outlined.OpenInNew else Icons.Outlined.Download,
                    contentDescription = null,
                    tint = cyanTint,
                    modifier = Modifier.size(15.dp),
                )
            }
            Text(
                stringResource(R.string.transfer_banner_received, banner.title),
                color = Brand.hudTextPrimary(isDark),
                style = MaterialTheme.typography.labelMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.widthIn(max = 170.dp),
            )
            Surface(
                onClick = onAction,
                shape = CircleShape,
                color = MaterialTheme.colorScheme.primary.copy(alpha = if (isDark) 0.28f else 0.14f),
                border = BorderStroke(1.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.45f)),
            ) {
                Text(
                    stringResource(if (banner.savedUri != null) R.string.transfer_open else R.string.transfer_save_and_open),
                    color = if (isDark) Color.White else MaterialTheme.colorScheme.primary,
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                )
            }
            IconButton(onClick = onDismiss, modifier = Modifier.size(26.dp)) {
                Icon(
                    Icons.Outlined.Close,
                    contentDescription = stringResource(R.string.close),
                    tint = Brand.hudTextSecondary(isDark),
                    modifier = Modifier.size(14.dp),
                )
            }
        }
    }
}

/** 看过游戏按键的说明（Settings.tipsSeen） */
private const val GAME_TIPS = "game"

/** 画面上方“防窥模式没能打开”的提示（关掉了就记在 dismissed 里） */
private const val PRIVACY_NOTICE = "privacy"

/** 画面上方“扩展副屏没能打开”的提示 */
private const val EXTEND_NOTICE = "extend"

// ───────────────────────────── 远控悬浮快捷球 / 灵动胶囊 ─────────────────────────────

/**
 * 磨砂玻璃悬浮控制球 + 可展开单步快捷胶囊：
 * - 默认是柔和的深色玻璃圆球（支持自由拖动并弹簧吸附到左/右边缘）；
 * - 开启贴边自动隐藏时，无操作 3.5 秒平滑收起为带品牌渐变光条的半透明侧边耳标，几乎零遮挡；
 * - 轻点圆球展开单步快捷胶囊（键盘 / 声音 / 传文件 / 更多菜单），高频操作无需再弹出整页菜单；
 * - 展开后点击任意按钮或空白/5 秒无操作自动收起。
 */
@Composable
private fun MenuHandle(
    bottomInset: androidx.compose.ui.unit.Dp,
    autoHide: Boolean,
    opacityPct: Int,
    menuOpen: Boolean,
    audioOn: Boolean,
    showTransferQuick: Boolean,
    onKeyboard: () -> Unit,
    mouseEnabled: Boolean,
    onMouse: () -> Unit,
    allowInput: Boolean,
    onToggleAudio: () -> Unit,
    onTransfer: () -> Unit,
    onOpenMenu: () -> Unit,
) {
    val density = LocalDensity.current
    val currentOpenMenu by rememberUpdatedState(onOpenMenu)
    var side by rememberSaveable { mutableFloatStateOf(1f) } // 0 左 1 右
    var fy by rememberSaveable { mutableFloatStateOf(0.35f) } // 纵向位置（比例）
    var drag by remember { mutableStateOf<Pair<Float, Float>?>(null) }
    var docked by remember { mutableStateOf(false) }
    var quickBarOpen by remember { mutableStateOf(false) }
    var wakeTick by remember { mutableIntStateOf(0) }

    LaunchedEffect(menuOpen) {
        if (menuOpen) quickBarOpen = false
    }

    LaunchedEffect(autoHide, drag, menuOpen, quickBarOpen, wakeTick) {
        if (drag != null || menuOpen) {
            docked = false
        } else if (quickBarOpen) {
            docked = false
            delay(4800L)
            quickBarOpen = false
        } else if (autoHide) {
            delay(3500L)
            docked = true
        } else {
            docked = false
        }
    }

    val isLeft = side < 0.5f
    val isDocked = docked && drag == null && !quickBarOpen
    val ballSize = 46.dp
    val quickCount = 2 + (if (showTransferQuick) 1 else 0) + (if (allowInput) 2 else 0)
    val expandedWidth = 46.dp + (quickCount * 38).dp + 12.dp

    val handleWidth by animateDpAsState(
        targetValue = when {
            drag != null -> ballSize
            quickBarOpen -> expandedWidth
            isDocked -> 26.dp
            else -> ballSize
        },
        animationSpec = if (drag != null) tween(0) else spring(
            dampingRatio = Spring.DampingRatioNoBouncy,
            stiffness = Spring.StiffnessMediumLow,
        ),
        label = "menuHandleWidth",
    )
    val handleHeight by animateDpAsState(
        targetValue = if (isDocked) 54.dp else ballSize,
        animationSpec = if (drag != null) tween(0) else spring(
            dampingRatio = Spring.DampingRatioNoBouncy,
            stiffness = Spring.StiffnessMediumLow,
        ),
        label = "menuHandleHeight",
    )
    val baseOpacity = (opacityPct.coerceIn(Settings.FLOAT_OPACITY_MIN, Settings.FLOAT_OPACITY_MAX) / 100f)
    val handleAlpha by animateFloatAsState(
        targetValue = when {
            drag != null -> 1f
            quickBarOpen -> (baseOpacity + 0.12f).coerceAtMost(1f)
            isDocked -> (baseOpacity * 0.65f).coerceAtLeast(0.22f)
            else -> baseOpacity
        },
        animationSpec = tween(220, easing = FastOutSlowInEasing),
        label = "menuHandleAlpha",
    )

    BoxWithConstraints(
        Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.safeDrawing)
            .padding(bottom = bottomInset),
    ) {
        val wPx = with(density) { maxWidth.toPx() }
        val hPx = with(density) { maxHeight.toPx() }
        LaunchedEffect(wPx, hPx) {
            drag = null
            quickBarOpen = false
        }
        val curWPx = with(density) { handleWidth.toPx() }
        val curHPx = with(density) { handleHeight.toPx() }
        val ballPx = with(density) { ballSize.toPx() }
        val margin = with(density) { if (isDocked) 0.dp.toPx() else 10.dp.toPx() }
        val targetX = if (isLeft) margin else (wPx - curWPx - margin).coerceAtLeast(0f)
        val targetY = (fy * (hPx - curHPx)).coerceIn(0f, (hPx - curHPx).coerceAtLeast(0f))
        val animX by animateFloatAsState(
            targetValue = targetX,
            animationSpec = if (drag != null) tween(0) else spring(
                dampingRatio = Spring.DampingRatioNoBouncy,
                stiffness = Spring.StiffnessMediumLow,
            ),
            label = "menuHandleX",
        )
        val animY by animateFloatAsState(
            targetValue = targetY,
            animationSpec = if (drag != null) tween(0) else spring(
                dampingRatio = Spring.DampingRatioNoBouncy,
                stiffness = Spring.StiffnessMediumLow,
            ),
            label = "menuHandleY",
        )
        val x = drag?.first ?: animX
        val y = drag?.second ?: animY

        // 展开快捷胶囊时点击空白处轻柔收起
        if (quickBarOpen) {
            Box(
                Modifier
                    .fillMaxSize()
                    .clickable(
                        indication = null,
                        interactionSource = remember { MutableInteractionSource() },
                    ) {
                        quickBarOpen = false
                        wakeTick++
                    },
            )
        }

        Box(
            Modifier
                .offset { IntOffset(x.roundToInt(), y.roundToInt()) }
                .size(width = handleWidth, height = handleHeight)
                .alpha(handleAlpha)
                .pointerInput(wPx, hPx, isLeft, isDocked) {
                    detectDragGestures(
                        onDragStart = {
                            docked = false
                            quickBarOpen = false
                            wakeTick++
                            val startX = if (isLeft) margin else (wPx - ballPx - margin).coerceAtLeast(0f)
                            val startY = (fy * (hPx - ballPx)).coerceIn(0f, (hPx - ballPx).coerceAtLeast(0f))
                            drag = startX to startY
                        },
                        onDragEnd = {
                            val (dx, dy) = drag ?: return@detectDragGestures
                            side = if (dx + ballPx / 2 < wPx / 2) 0f else 1f
                            fy = if (hPx > ballPx) (dy / (hPx - ballPx)).coerceIn(0f, 1f) else 0f
                            drag = null
                            wakeTick++
                        },
                        onDragCancel = {
                            drag = null
                            wakeTick++
                        },
                    ) { change, amount ->
                        change.consume()
                        val (cx, cy) = drag ?: (targetX to targetY)
                        drag = (cx + amount.x).coerceIn(0f, (wPx - ballPx).coerceAtLeast(0f)) to
                            (cy + amount.y).coerceIn(0f, (hPx - ballPx).coerceAtLeast(0f))
                    }
                },
            contentAlignment = if (isDocked) {
                if (isLeft) Alignment.CenterStart else Alignment.CenterEnd
            } else {
                Alignment.Center
            },
        ) {
            if (isDocked) {
                val pillShape = if (isLeft) {
                    RoundedCornerShape(topEnd = 12.dp, bottomEnd = 12.dp)
                } else {
                    RoundedCornerShape(topStart = 12.dp, bottomStart = 12.dp)
                }
                Box(
                    Modifier
                        .fillMaxSize()
                        .clickable(
                            indication = null,
                            interactionSource = remember { MutableInteractionSource() },
                        ) {
                            docked = false
                            quickBarOpen = true
                            wakeTick++
                        },
                    contentAlignment = if (isLeft) Alignment.CenterStart else Alignment.CenterEnd,
                ) {
                    val isDarkPill = LocalAirhandDark.current
                    Box(
                        Modifier
                            .size(width = 12.dp, height = 52.dp)
                            .shadow(8.dp, pillShape, ambientColor = Brand.c1.copy(alpha = 0.35f), spotColor = Brand.c2.copy(alpha = 0.4f))
                            .clip(pillShape)
                            .background(Brand.pillBrush(isDarkPill))
                            .border(1.dp, Brand.pillBorder(isDarkPill), pillShape),
                        contentAlignment = Alignment.Center,
                    ) {
                        Box(
                            Modifier
                                .size(width = 3.5.dp, height = 22.dp)
                                .clip(CircleShape)
                                .background(Brand.gradient),
                        )
                    }
                }
            } else if (quickBarOpen && drag == null) {
                val isDarkPill = LocalAirhandDark.current
                val capsuleShape = CircleShape
                Row(
                    Modifier
                        .fillMaxSize()
                        .shadow(14.dp, capsuleShape, ambientColor = Color.Black.copy(alpha = if (isDarkPill) 0.6f else 0.24f), spotColor = Brand.c2.copy(alpha = 0.35f))
                        .clip(capsuleShape)
                        .background(Brand.pillBrush(isDarkPill))
                        .border(1.dp, Brand.pillBorder(isDarkPill), capsuleShape)
                        .padding(horizontal = 5.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    if (isLeft) {
                        QuickPillBrandOrb {
                            quickBarOpen = false
                            wakeTick++
                        }
                    }
                    if (allowInput) {
                        QuickPillIcon(Icons.Outlined.Keyboard, stringResource(R.string.vi_keyboard)) {
                            quickBarOpen = false
                            wakeTick++
                            onKeyboard()
                        }
                        QuickPillIcon(
                            Icons.Outlined.Mouse,
                            stringResource(if (mouseEnabled) R.string.vi_mouse_exit else R.string.vi_mouse),
                            active = mouseEnabled,
                        ) {
                            quickBarOpen = false
                            wakeTick++
                            onMouse()
                        }
                    }
                    QuickPillIcon(
                        if (audioOn) Icons.AutoMirrored.Outlined.VolumeUp else Icons.AutoMirrored.Outlined.VolumeOff,
                        stringResource(if (audioOn) R.string.menu_sound_on else R.string.menu_sound_off),
                        active = audioOn,
                    ) {
                        wakeTick++
                        onToggleAudio()
                    }
                    if (showTransferQuick) {
                        QuickPillIcon(Icons.Outlined.Description, stringResource(R.string.cat_drop)) {
                            quickBarOpen = false
                            wakeTick++
                            onTransfer()
                        }
                    }
                    QuickPillIcon(Icons.Outlined.Tune, stringResource(R.string.menu)) {
                        quickBarOpen = false
                        wakeTick++
                        currentOpenMenu()
                    }
                    if (!isLeft) {
                        QuickPillBrandOrb {
                            quickBarOpen = false
                            wakeTick++
                        }
                    }
                }
            } else {
                val isDarkPill = LocalAirhandDark.current
                Box(
                    Modifier
                        .size(ballSize)
                        .shadow(12.dp, CircleShape, ambientColor = Color.Black.copy(alpha = if (isDarkPill) 0.55f else 0.24f), spotColor = Brand.c2.copy(alpha = 0.38f))
                        .clip(CircleShape)
                        .background(Brand.pillBrush(isDarkPill))
                        .border(1.dp, Brand.pillBorder(isDarkPill), CircleShape)
                        .clickable {
                            wakeTick++
                            quickBarOpen = true
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    androidx.compose.foundation.Image(
                        painterResource(R.drawable.ic_yunshu_brand),
                        stringResource(R.string.menu),
                        Modifier.size(32.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun QuickPillBrandOrb(onClick: () -> Unit) {
    androidx.compose.foundation.Image(
        painterResource(R.drawable.ic_yunshu_brand),
        stringResource(R.string.menu),
        Modifier.size(34.dp).clickable(onClick = onClick),
    )
}

@Composable
private fun QuickPillIcon(
    icon: ImageVector,
    desc: String,
    active: Boolean = false,
    onClick: () -> Unit,
) {
    val isDark = LocalAirhandDark.current
    val bg = when {
        active && isDark -> Brand.accent.copy(alpha = 0.26f)
        active -> MaterialTheme.colorScheme.primary.copy(alpha = 0.14f)
        else -> Brand.hudIconBg(isDark)
    }
    val tint = when {
        active && isDark -> Color(0xFFDDE4FF)
        active -> MaterialTheme.colorScheme.primary
        else -> Brand.hudIconTint(isDark)
    }
    Box(
        Modifier
            .size(34.dp)
            .clip(CircleShape)
            .background(bg)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, desc, tint = tint, modifier = Modifier.size(18.dp))
    }
}

// ───────────────────────────── 画面上方的状态信息 ─────────────────────────────

/**
 * 远程画面上方的状态信息（设置里打开）：走的路、编码格式、帧率、分辨率、码率、解码器、解码耗时、延迟、抖动、卡顿帧、FEC 恢复与 HDR 状态；
 * 还不知道的是 "--"。会话的状态自己取：每秒、每半秒都在变，放在 [PhoneSession] 里取的话整个画面跟着重组（关着也一样）。
 * 没有接着点击的东西，按在上面照样落到下面的画面上。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun StatsHud(session: RemoteSession, displayHz: Float = 0f) {
    val stats by session.stats.collectAsState()
    val encoder by session.encoder.collectAsState()
    val decoder by session.decoderStats.collectAsState()
    val video by session.videoSize.collectAsState()
    val hdrActive by session.hdrActive.collectAsState()
    val quality by session.quality.collectAsState()
    val st = stats
    val dec = decoder
    val none = "--"
    val (w, h) = video ?: st?.takeIf { it.width > 0 }?.let { it.width to it.height } ?: (0 to 0)
    fun fmtKbps(kbps: Float): String =
        if (kbps >= 1000f) "%.1fM".format(Locale.US, kbps / 1000f) else "${kbps.roundToInt()}k"
    fun fmtStage(p50: Float?, p95: Float?): String =
        if (p50 != null && p95 != null) "%.1f/%.1fms".format(Locale.US, p50, p95) else none
    // 走的路 + 网卡：收到画面之后才知道
    val pathBase = st?.takeIf { w > 0 }?.let { stringResource(hudPathLabelRes(it)) } ?: none
    val nicInfo = listOfNotNull(st?.nic, st?.hostNic).distinct().joinToString("→")
    val link = if (nicInfo.isNotEmpty() && pathBase != none) "$pathBase ($nicInfo)" else pathBase
    val codec = (dec?.codec ?: encoder?.codec)?.label ?: none
    val targetFpsVal = st?.targetFps ?: quality.fps
    val actualFpsVal = dec?.renderedFps ?: st?.fps
    val fps = actualFpsVal?.let { "%.1f/%d".format(Locale.US, it, targetFpsVal) } ?: none
    val hostFps = st?.hostFps?.takeIf { it > 0f }?.let { "%.1f".format(Locale.US, it) }
    val resolution = if (w > 0) "$w×$h" else none
    val targetKbpsVal = st?.targetKbps ?: quality.kbps
    val bitrate = st?.kbps?.takeIf { it > 0f }?.let {
        "${fmtKbps(it)}/${fmtKbps(targetKbpsVal.toFloat())}"
    } ?: none
    val hardware = dec?.let { stringResource(if (it.hardware) R.string.hud_decoder_hw else R.string.hud_decoder_sw) } ?: none
    val rtt = st?.rttMs?.let { "${it.roundToInt()}ms" } ?: none
    val jitter = st?.jitterMs?.let { "%.1fms".format(Locale.US, it) } ?: none
    val stall = st?.let { "%.1f%%".format(Locale.US, it.stallPct) } ?: none
    val fec = st?.takeIf { it.fecRecovered > 0L || it.rawLossPct > 0f }?.let { "+${it.fecRecovered}" }
    val rawLoss = st?.takeIf { it.rawLossPct > 0f }?.let { "%.1f%%".format(Locale.US, it.rawLossPct) }
    val stages = st?.stages
    val capStage = fmtStage(stages?.captureMs?.p50, stages?.captureMs?.p95)
    val encStage = fmtStage(stages?.encodeMs?.p50, stages?.encodeMs?.p95)
    val sndStage = fmtStage(stages?.sendMs?.p50, stages?.sendMs?.p95)
    val netStage = fmtStage(stages?.netMs?.p50, stages?.netMs?.p95)
    val decStage = fmtStage(dec?.recvToDecodeP50Ms ?: dec?.decodeP50Ms, dec?.recvToDecodeP95Ms ?: dec?.decodeP95Ms)
    val prsStage = fmtStage(dec?.presentP50Ms, dec?.presentP95Ms)
    val g2gP50 = if (stages != null && stages.netMs != null && (dec?.recvToDecodeP50Ms != null || dec?.decodeP50Ms != null)) {
        val sum = stages.captureMs.p50 + stages.encodeMs.p50 + stages.sendMs.p50 + stages.netMs.p50 +
            (dec.recvToDecodeP50Ms ?: dec.decodeP50Ms ?: 0f) + (dec.presentP50Ms ?: 0f)
        "%.1fms".format(Locale.US, sum)
    } else null
    val dropsText = "c${st?.dropCapture ?: 0}/n${st?.dropNet ?: 0}/d${dec?.dropDecode ?: 0}/r${dec?.dropRenderExpired ?: 0}"

    val isDark = LocalAirhandDark.current
    Box(
        Modifier
            .widthIn(max = 680.dp)
            .shadow(10.dp, RoundedCornerShape(14.dp))
            .clip(RoundedCornerShape(14.dp))
            .background(Brand.hudBg(isDark))
            .border(1.dp, Brand.hudBorderColor(isDark), RoundedCornerShape(14.dp))
            .padding(horizontal = 13.dp, vertical = 8.dp),
    ) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            HudItem(stringResource(R.string.hud_connection), link)
            HudItem(stringResource(R.string.hud_codec), if (hdrActive) "$codec HDR10" else codec)
            HudItem(stringResource(R.string.hud_resolution), resolution)
            HudItem(stringResource(R.string.hud_fps), fps)
            hostFps?.let { HudItem(stringResource(R.string.hud_host_fps), it) }
            if (displayHz > 0f) {
                HudItem(stringResource(R.string.hud_display_hz), "${displayHz.roundToInt()}Hz")
            }
            HudItem(stringResource(R.string.hud_bitrate), bitrate)
            HudItem(stringResource(R.string.hud_decoder), hardware)
            HudItem(stringResource(R.string.hud_rtt), rtt)
            HudItem(stringResource(R.string.hud_jitter), jitter)
            HudItem(stringResource(R.string.hud_drops), dropsText)
            HudItem(stringResource(R.string.hud_stall), stall)
            dec?.frameGapP95Ms?.let { gap ->
                HudItem(stringResource(R.string.hud_frame_gap), "%.1fms".format(Locale.US, gap))
            }
            if (stages != null) {
                HudItem(stringResource(R.string.hud_capture), capStage)
                HudItem(stringResource(R.string.hud_encode), encStage)
                HudItem(stringResource(R.string.hud_send), sndStage)
                HudItem(stringResource(R.string.hud_net), netStage)
            }
            HudItem(stringResource(R.string.hud_decode_time), decStage)
            HudItem(stringResource(R.string.hud_present), prsStage)
            g2gP50?.let { HudItem(stringResource(R.string.hud_total), it) }
            fec?.let { HudItem(stringResource(R.string.hud_fec), it) }
            rawLoss?.let { HudItem(stringResource(R.string.hud_raw_loss), it) }
        }
    }
}

@Composable
private fun HudItem(label: String, value: String) {
    val isDark = LocalAirhandDark.current
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(
            "$label: ",
            color = Brand.hudTextSecondary(isDark),
            fontSize = 11.sp,
            lineHeight = 14.sp,
            maxLines = 1,
        )
        Text(
            value,
            color = Brand.hudTextPrimary(isDark),
            fontSize = 11.sp,
            lineHeight = 14.sp,
            fontWeight = FontWeight.SemiBold,
            style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
            maxLines = 1,
        )
    }
}

// ───────────────────────────── 菜单 ─────────────────────────────

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MainMenu(
    session: RemoteSession,
    name: String,
    landscape: Boolean,
    gameOn: Boolean,
    os: OsKind,
    powerEnabled: Boolean,
    viewOnlyOn: Boolean,
    onToggleViewOnly: () -> Unit,
    onRotate: () -> Unit,
    onKeyboard: () -> Unit,
    onVirtualKeyboard: () -> Unit,
    mouseEnabled: Boolean,
    onMouse: () -> Unit,
    onPage: (Page) -> Unit,
    onClose: () -> Unit,
    onSuspend: () -> Unit,
    onDisconnect: () -> Unit,
) {
    val stats by session.stats.collectAsState()
    val video by session.videoSize.collectAsState()
    val encoder by session.encoder.collectAsState()
    val audioOn by session.audioOn.collectAsState()
    val avSyncOn by session.avSyncOn.collectAsState()
    val mouseLock by session.mouseLock.collectAsState()
    val hostOs by session.hostOs.collectAsState()
    val privacy by session.privacyState.collectAsState()
    val extend by session.extendState.collectAsState()
    val app = AirhandApp.instance

    val isDark = LocalAirhandDark.current
    Surface(
        shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = if (isDark) 0.78f else 0.94f),
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = if (isDark) 0.65f else 0.9f)),
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 2.dp),
    ) {
        Row(Modifier.padding(start = 14.dp, end = 6.dp, top = 10.dp, bottom = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            OsAvatar(hostOs, 42.dp)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(name.ifBlank { Code.format(session.code) }, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val parts = listOfNotNull(
                    stats?.takeIf { it.width > 0 }?.let { stringResource(pathLabelRes(it)) },
                    stats?.rttMs?.let { stringResource(R.string.latency_ms, it.roundToInt()) },
                    stats?.let { "${it.fps.roundToInt()} fps" },
                    (video ?: stats?.takeIf { it.width > 0 }?.let { it.width to it.height })?.let { "${it.first}×${it.second}" },
                    encoder?.codec?.label,
                )
                Text(
                    parts.joinToString(" · ").ifEmpty { Code.format(session.code) },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            IconButton(onClick = onClose) { Icon(Icons.Outlined.Close, stringResource(R.string.close)) }
        }
    }
    Spacer(Modifier.height(10.dp))

    if (!viewOnlyOn && os != OsKind.IOS) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp)) {
            Action(Icons.Outlined.Keyboard, stringResource(R.string.vi_keyboard), Modifier.weight(1f), onClick = onVirtualKeyboard)
            Action(
                Icons.Outlined.Mouse,
                stringResource(if (mouseEnabled) R.string.vi_mouse_exit else R.string.vi_mouse),
                Modifier.weight(1f),
                active = mouseEnabled,
                onClick = onMouse,
            )
            Action(Icons.Outlined.KeyboardCommandKey, stringResource(R.string.vi_ime), Modifier.weight(1f), onClick = onKeyboard)
        }
    }
    FlowRow(
        Modifier.padding(horizontal = 12.dp),
        maxItemsInEachRow = 3,
    ) {
        val cell = Modifier.weight(1f)
        Action(
            if (audioOn) Icons.AutoMirrored.Outlined.VolumeUp else Icons.AutoMirrored.Outlined.VolumeOff,
            stringResource(if (audioOn) R.string.menu_sound_on else R.string.menu_sound_off),
            cell,
            active = audioOn,
        ) { session.setAudio(!audioOn) }
        Action(
            if (landscape) Icons.Outlined.StayCurrentPortrait else Icons.Outlined.StayCurrentLandscape,
            stringResource(if (landscape) R.string.menu_to_portrait else R.string.menu_to_landscape),
            cell,
            onClick = onRotate,
        )
        Action(Icons.Outlined.LinkOff, stringResource(R.string.disconnect), cell, danger = true, onClick = onDisconnect)
    }

    HorizontalDivider(
        Modifier.padding(horizontal = 20.dp, vertical = 10.dp),
        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
    )

    // 规整 2×3 分类卡片网格
    FlowRow(
        Modifier.padding(horizontal = 12.dp),
        maxItemsInEachRow = 3,
    ) {
        val cell = Modifier.weight(1f)
        val muteHostOn by session.muteHostAudioOn.collectAsState()
        val settings by app.settings.flow.collectAsState()
        Action(
            Icons.Outlined.HighQuality,
            stringResource(R.string.cat_display_audio),
            cell,
            active = privacy?.active == true || extend?.active == true || ((avSyncOn || muteHostOn) && audioOn),
        ) { onPage(Page.DISPLAY_AUDIO) }
        if (settings.transferFloatMenu) {
            Action(
                Icons.Outlined.Description,
                stringResource(R.string.cat_drop),
                cell,
                active = settings.transferNotificationPinned,
            ) { onPage(Page.DROP) }
        }
        Action(Icons.Outlined.Mouse, stringResource(R.string.cat_mouse_touch), cell, active = mouseLock) { onPage(Page.MOUSE_TOUCH) }
        Action(Icons.Outlined.KeyboardCommandKey, stringResource(R.string.cat_keyboard), cell) { onPage(Page.KEYBOARD) }
        Action(Icons.Outlined.SportsEsports, stringResource(R.string.cat_on_screen_keys), cell, active = gameOn) { onPage(Page.ON_SCREEN_KEYS) }
        Action(Icons.Outlined.Visibility, stringResource(R.string.view_only_toggle), cell, active = viewOnlyOn, onClick = onToggleViewOnly)
        Action(Icons.Outlined.PictureInPictureAlt, stringResource(R.string.vi_suspend), cell, onClick = onSuspend)
        if (powerEnabled) {
            Action(Icons.Outlined.PowerSettingsNew, stringResource(R.string.power_menu), cell) { onPage(Page.POWER) }
        }
        Action(Icons.AutoMirrored.Outlined.HelpOutline, stringResource(R.string.cat_help_info), cell) { onPage(Page.HELP) }
    }
}

private fun powerLabelRes(action: String): Int = when (action) {
    "lock" -> R.string.power_lock
    "sleep" -> R.string.power_sleep
    "restart" -> R.string.power_restart
    else -> R.string.power_shutdown
}

@Composable
private fun PowerCategoryPage(onSelect: (String) -> Unit) {
    val c = MaterialTheme.colorScheme
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        val items = listOf(
            Triple("lock", R.string.power_lock, Icons.Outlined.Lock),
            Triple("sleep", R.string.power_sleep, Icons.Outlined.Bedtime),
            Triple("restart", R.string.power_restart, Icons.Outlined.RestartAlt),
            Triple("shutdown", R.string.power_shutdown, Icons.Outlined.PowerSettingsNew),
        )
        items.forEach { (action, labelRes, icon) ->
            val danger = action == "shutdown" || action == "restart"
            Surface(
                onClick = { onSelect(action) },
                shape = RoundedCornerShape(16.dp),
                color = if (danger) c.errorContainer.copy(alpha = 0.25f) else c.surfaceContainerHigh,
                border = BorderStroke(
                    1.dp,
                    if (danger) c.error.copy(alpha = 0.35f) else c.outlineVariant.copy(alpha = 0.5f),
                ),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Icon(icon, null, tint = if (danger) c.error else c.primary, modifier = Modifier.size(22.dp))
                    Text(
                        stringResource(labelRes),
                        style = MaterialTheme.typography.titleSmall,
                        color = if (danger) c.error else c.onSurface,
                    )
                }
            }
        }
    }
}

@Composable
private fun ModeCard(icon: ImageVector, title: String, desc: String, selected: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val c = MaterialTheme.colorScheme
    val isDark = LocalAirhandDark.current
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(18.dp),
        color = if (selected) c.primary.copy(alpha = if (isDark) 0.16f else 0.12f) else c.surfaceContainerHigh.copy(alpha = if (isDark) 0.72f else 0.94f),
        border = BorderStroke(
            if (selected) 1.5.dp else 1.dp,
            if (selected) c.primary.copy(alpha = 0.72f) else c.outlineVariant.copy(alpha = if (isDark) 0.55f else 0.9f),
        ),
        modifier = modifier,
    ) {
        Column(Modifier.padding(14.dp)) {
            Box(
                Modifier
                    .size(34.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(if (selected) c.primaryContainer else c.surfaceContainerHighest),
                contentAlignment = Alignment.Center,
            ) {
                Icon(icon, null, tint = if (selected) c.primary else c.onSurfaceVariant, modifier = Modifier.size(19.dp))
            }
            Spacer(Modifier.height(9.dp))
            Text(title, style = MaterialTheme.typography.titleSmall)
            Spacer(Modifier.height(2.dp))
            Text(desc, style = MaterialTheme.typography.bodySmall, color = c.onSurfaceVariant)
        }
    }
}

@Composable
private fun Action(
    icon: ImageVector,
    label: String,
    modifier: Modifier,
    active: Boolean = false,
    enabled: Boolean = true,
    danger: Boolean = false,
    onClick: () -> Unit,
) {
    val c = MaterialTheme.colorScheme
    val isDark = LocalAirhandDark.current
    val tileShape = RoundedCornerShape(18.dp)
    val tileBg = when {
        danger -> c.errorContainer.copy(alpha = if (isDark) 0.32f else 0.85f)
        active -> c.primary.copy(alpha = if (isDark) 0.16f else 0.12f)
        else -> c.surfaceContainerHigh.copy(alpha = if (isDark) 0.65f else 0.92f)
    }
    val tileBorder = when {
        danger -> c.error.copy(alpha = 0.42f)
        active -> c.primary.copy(alpha = 0.48f)
        else -> c.outlineVariant.copy(alpha = if (isDark) 0.45f else 0.85f)
    }
    Surface(
        onClick = onClick,
        enabled = enabled,
        shape = tileShape,
        color = tileBg,
        border = BorderStroke(1.dp, tileBorder),
        modifier = modifier
            .padding(4.dp)
            .alpha(if (enabled) 1f else 0.38f),
    ) {
        Column(
            Modifier.padding(horizontal = 6.dp, vertical = 12.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(
                Modifier
                    .size(40.dp)
                    .clip(RoundedCornerShape(13.dp))
                    .background(
                        when {
                            danger -> c.errorContainer.copy(alpha = 0.72f)
                            active -> c.primaryContainer
                            else -> c.surfaceContainerHighest.copy(alpha = 0.8f)
                        },
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    icon,
                    null,
                    tint = if (danger) c.error else if (active) c.primary else c.onSurface,
                    modifier = Modifier.size(20.dp),
                )
            }
            Spacer(Modifier.height(7.dp))
            Text(
                label,
                style = MaterialTheme.typography.labelMedium,
                color = if (danger) c.error else c.onSurface,
                textAlign = TextAlign.Center,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun SubPage(title: String, onBack: () -> Unit, content: @Composable () -> Unit) {
    Row(Modifier.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Outlined.ArrowBack, stringResource(R.string.back)) }
        Text(title, style = MaterialTheme.typography.titleMedium)
    }
    Spacer(Modifier.height(4.dp))
    content()
}

internal data class Combo(val label: Int, val codes: List<String>) {
    fun keys(os: OsKind): String = codes.joinToString(" + ") {
        VirtualKeys.label(it, shift = false, mac = os == OsKind.MAC)
    }
}

internal fun combos(os: OsKind): List<Combo> = when (os) {
    OsKind.ANDROID, OsKind.IOS -> emptyList()
    OsKind.MAC -> listOf(
        Combo(R.string.vi_region, listOf("MetaLeft", "ShiftLeft", "Digit4")),
        Combo(R.string.vi_mac_full, listOf("MetaLeft", "ShiftLeft", "Digit3")),
        Combo(R.string.combo_cmd_tab, listOf("MetaLeft", "Tab")),
        Combo(R.string.combo_spotlight, listOf("MetaLeft", "Space")),
        Combo(R.string.combo_mission_control, listOf("ControlLeft", "ArrowUp")),
        Combo(R.string.combo_close_window, listOf("MetaLeft", "KeyW")),
        Combo(R.string.combo_cmd_q, listOf("MetaLeft", "KeyQ")),
        Combo(R.string.combo_force_quit, listOf("MetaLeft", "AltLeft", "Escape")),
        Combo(R.string.combo_lock, listOf("ControlLeft", "MetaLeft", "KeyQ")),
        Combo(R.string.combo_screenshot_mac, listOf("MetaLeft", "ShiftLeft", "Digit5")),
        Combo(R.string.combo_copy, listOf("MetaLeft", "KeyC")),
        Combo(R.string.combo_paste, listOf("MetaLeft", "KeyV")),
        Combo(R.string.combo_undo, listOf("MetaLeft", "KeyZ")),
    )
    OsKind.LINUX -> listOf(
        Combo(R.string.combo_print_screen, listOf("PrintScreen")),
        Combo(R.string.combo_alt_tab, listOf("AltLeft", "Tab")),
        Combo(R.string.combo_close_window, listOf("AltLeft", "F4")),
        Combo(R.string.combo_copy, listOf("ControlLeft", "KeyC")),
        Combo(R.string.combo_paste, listOf("ControlLeft", "KeyV")),
        Combo(R.string.combo_undo, listOf("ControlLeft", "KeyZ")),
    )
    else -> listOf(
        Combo(R.string.vi_region, listOf("MetaLeft", "ShiftLeft", "KeyS")),
        Combo(R.string.vi_win_window, listOf("AltLeft", "PrintScreen")),
        Combo(R.string.vi_win_full, listOf("MetaLeft", "PrintScreen")),
        Combo(R.string.combo_ctrl_alt_del, listOf("ControlLeft", "AltLeft", "Delete")),
        Combo(R.string.combo_alt_tab, listOf("AltLeft", "Tab")),
        Combo(R.string.combo_win, listOf("MetaLeft")),
        Combo(R.string.combo_win_tab, listOf("MetaLeft", "Tab")),
        Combo(R.string.combo_win_d, listOf("MetaLeft", "KeyD")),
        Combo(R.string.combo_win_desktop_left, listOf("ControlLeft", "MetaLeft", "ArrowLeft")),
        Combo(R.string.combo_win_desktop_right, listOf("ControlLeft", "MetaLeft", "ArrowRight")),
        Combo(R.string.combo_win_e, listOf("MetaLeft", "KeyE")),
        Combo(R.string.combo_lock, listOf("MetaLeft", "KeyL")),
        Combo(R.string.combo_close_window, listOf("AltLeft", "F4")),
        Combo(R.string.combo_task_manager, listOf("ControlLeft", "ShiftLeft", "Escape")),
        Combo(R.string.combo_copy, listOf("ControlLeft", "KeyC")),
        Combo(R.string.combo_paste, listOf("ControlLeft", "KeyV")),
        Combo(R.string.combo_undo, listOf("ControlLeft", "KeyZ")),
        Combo(R.string.combo_print_screen, listOf("PrintScreen")),
    )
}

/** 控制 Mac 时互换外接键盘的 Ctrl 和 ⌘：只换键盘上的键，下面的快捷键和键盘上方的特殊键不变。按设备记住 */
@Composable
private fun SwapCtrlCommand(session: RemoteSession) {
    val on by session.swapCtrlCommand.collectAsState()
    ListItem(
        headlineContent = { Text(stringResource(R.string.swap_ctrl_command)) },
        supportingContent = { Text(stringResource(R.string.swap_ctrl_command_desc)) },
        trailingContent = { YunshuSwitch(checked = on, onCheckedChange = session::setSwapCtrlCommand) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .fillMaxWidth()
            .clickable { session.setSwapCtrlCommand(!on) }
            .padding(horizontal = 8.dp),
    )
    HorizontalDivider(Modifier.padding(vertical = 8.dp, horizontal = 16.dp))
}

@Composable
private fun Shortcuts(os: OsKind, shortcuts: List<Combo>, onSend: (List<String>) -> Unit) {
    shortcuts.forEach { c ->
        Text(
            "${stringResource(c.label)} · ${c.keys(os)}",
            style = MaterialTheme.typography.bodyLarge,
            modifier = Modifier
                .fillMaxWidth()
                .clickable { onSend(c.codes) }
                .padding(horizontal = 24.dp, vertical = 14.dp),
        )
    }
}

/** 系统操作的名字 */
@Composable
fun actionLabel(a: SystemAction): String = stringResource(
    when (a) {
        SystemAction.BACK -> R.string.action_back
        SystemAction.HOME -> R.string.action_home
        SystemAction.RECENTS -> R.string.action_recents
        SystemAction.NOTIFICATIONS -> R.string.action_notifications
        SystemAction.QUICK_SETTINGS -> R.string.action_quick_settings
        SystemAction.SCREENSHOT -> R.string.action_screenshot
        SystemAction.LOCK_SCREEN -> R.string.action_lock_screen
        SystemAction.POWER_MENU -> R.string.action_power_menu
        SystemAction.VOLUME_UP -> R.string.action_volume_up
        SystemAction.VOLUME_DOWN -> R.string.action_volume_down
    },
)

@Composable
private fun SystemActions(actions: List<SystemAction>, onSend: (SystemAction) -> Unit) {
    actions.forEach { a ->
        Text(
            actionLabel(a),
            style = MaterialTheme.typography.bodyLarge,
            modifier = Modifier
                .fillMaxWidth()
                .clickable { onSend(a) }
                .padding(horizontal = 24.dp, vertical = 14.dp),
        )
    }
}

@Composable
private fun Displays(session: RemoteSession, onDone: () -> Unit) {
    val displays by session.displays.collectAsState()
    val current by session.currentDisplay.collectAsState()
    val extendState by session.extendState.collectAsState()
    val extendDisplay by session.extendDisplay.collectAsState()
    displays.forEach { d ->
        val isExtended = extendState == ExtendState.ON && extendDisplay != null && d.name == extendDisplay
        val suffix = buildString {
            if (d.primary) append(" · ").append(stringResource(R.string.display_primary))
            if (isExtended) append(" · ").append(stringResource(R.string.display_extended))
        }
        Row(
            Modifier
                .fillMaxWidth()
                .clickable {
                    session.selectDisplay(d.index)
                    onDone()
                }
                .padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            RadioButton(selected = d.index == current, onClick = null)
            Spacer(Modifier.width(12.dp))
            Column {
                Text(
                    stringResource(R.string.display_n, d.index + 1) + suffix,
                    style = MaterialTheme.typography.bodyLarge,
                )
                Text("${d.width} × ${d.height}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Quality(session: RemoteSession) {
    val q by session.quality.collectAsState()
    val hello by session.hello.collectAsState()
    val encoder by session.encoder.collectAsState()
    val appSettings by AirhandApp.instance.settings.flow.collectAsState()
    var sliderPos by remember(session, q) { mutableStateOf<Float?>(null) }
    val previewKbps = sliderPos?.let(::sliderToKbps) ?: q.kbps
    val preview = q.copy(kbps = previewKbps)
    Box(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp)) {
        QualityDeck(
            selected = Preset.matchClarity(preview) ?: Preset.DEFAULT,
            codec = q.codec.wire,
            custom = preview.takeIf { Preset.match(it) == null },
            simpleMode = !appSettings.advancedMode,
        ) { preset ->
            sliderPos = null
            session.setQuality(preset.quality(q.codec, q.hdr), manualLimit = false)
        }
    }

    HorizontalDivider(Modifier.padding(vertical = 8.dp, horizontal = 16.dp))

    StreamResolutionPicker(session)

    // 预设自动匹配帧率，手动设置的码率保持不变。
    Text(stringResource(R.string.quality_fps), style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(horizontal = 24.dp, vertical = 4.dp))
    FlowRow(Modifier.padding(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        (listOf(15, 24, 30) + VirtualDisplaySpec.REFRESH_RATES).forEach { fps ->
            FilterChip(
                selected = q.fps == fps,
                onClick = { session.setFps(fps) },
                label = { Text("$fps fps") },
            )
        }
    }

    // 自定义码率上限（1 ~ 200 Mbps 对数滑块，兼顾低码率微调与 150~200 Mbps 极限画质）
    Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 6.dp)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.quality_bitrate), style = MaterialTheme.typography.bodyMedium)
            Text(
                formatBitrate(previewKbps),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
            )
        }
        Slider(
            value = sliderPos ?: kbpsToSlider(q.kbps),
            onValueChange = { sliderPos = it },
            onValueChangeFinished = {
                val target = sliderPos?.let(::sliderToKbps)
                sliderPos = null
                if (target != null && target != q.kbps && session.quality.value == q) {
                    session.setQuality(q.copy(kbps = target))
                }
            },
            valueRange = 0f..1f,
        )
    }

    ToggleRow(
        title = stringResource(R.string.quality_adaptive),
        desc = stringResource(R.string.quality_adaptive_desc),
        checked = q.adaptive,
    ) { v -> session.setQuality(q.copy(adaptive = v)) }

    ToggleRow(
        title = stringResource(R.string.quality_hdr),
        desc = stringResource(R.string.quality_hdr_desc),
        checked = q.hdr,
    ) { v -> session.setHdr(v) }

    HorizontalDivider(Modifier.padding(vertical = 8.dp, horizontal = 16.dp))
    Text(stringResource(R.string.codec), style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(horizontal = 24.dp, vertical = 4.dp))
    val hostCodecs = hello?.codecs ?: listOf(Codec.H264)
    FlowRow(Modifier.padding(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Codec.PRIORITY.reversed().forEach { c ->
            val ok = c in hostCodecs && c in VideoDecoder.decodable
            FilterChip(
                selected = q.codec == c,
                onClick = { session.setQuality(q.copy(codec = c)) },
                enabled = ok,
                label = { Text(c.label) },
            )
        }
    }
    encoder?.let { e ->
        Text(
            stringResource(R.string.encoder_info, e.codec.label, e.width, e.height, e.name, stringResource(if (e.hardware) R.string.hardware else R.string.software)),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
        )
    }
}

/** The streaming cap is independent of the remote desktop / virtual monitor size. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun StreamResolutionPicker(session: RemoteSession) {
    val quality by session.quality.collectAsState()
    val video by session.videoSize.collectAsState()
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 6.dp)) {
        Text(stringResource(R.string.stream_short_edge), style = MaterialTheme.typography.titleSmall)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (short in listOf(720, 1080, 1440, 2160, 0)) {
                FilterChip(
                    selected = quality.maxShort == short,
                    onClick = { session.setQuality(quality.copy(maxShort = short), manualLimit = true) },
                    label = { Text(if (short == 0) stringResource(R.string.preset_native) else "${short}p") },
                )
            }
        }
        video?.let { (width, height) ->
            Text(
                stringResource(R.string.stream_received_size, width, height),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

private const val MIN_CUSTOM_KBPS = 1_000
private const val MAX_CUSTOM_KBPS = 200_000

private fun kbpsToSlider(kbps: Int): Float {
    val clamped = kbps.coerceIn(MIN_CUSTOM_KBPS, MAX_CUSTOM_KBPS).toDouble()
    return (ln(clamped / MIN_CUSTOM_KBPS) / ln(MAX_CUSTOM_KBPS.toDouble() / MIN_CUSTOM_KBPS)).toFloat().coerceIn(0f, 1f)
}

private fun sliderToKbps(t: Float): Int {
    val raw = MIN_CUSTOM_KBPS * (MAX_CUSTOM_KBPS.toDouble() / MIN_CUSTOM_KBPS).pow(t.coerceIn(0f, 1f).toDouble())
    val step = when {
        raw < 10_000 -> 100
        raw < 50_000 -> 2_000
        else -> 5_000
    }
    return ((raw / step).roundToInt() * step).coerceIn(MIN_CUSTOM_KBPS, MAX_CUSTOM_KBPS)
}

private fun formatBitrate(kbps: Int): String =
    if (kbps % 1000 == 0) "${kbps / 1000} Mbps" else "%.1f Mbps".format(Locale.US, kbps / 1000.0)

/** 分类 1：视频与画面（状态浮窗、自动旋转、自适应分辨率、画面缩放、画质/编码、多屏切换、防窥模式） */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun VideoCategoryPage(
    session: RemoteSession,
    view: RemoteView,
    os: OsKind,
    settings: Settings,
    onUpdate: ((Settings) -> Settings) -> Unit,
    onClose: () -> Unit,
) {
    val displays by session.displays.collectAsState()
    val privacy by session.privacyState.collectAsState()
    val extend by session.extendState.collectAsState()
    val adaptiveRes by session.adaptiveResolution.collectAsState()

    ToggleRow(
        title = stringResource(R.string.show_stats),
        desc = stringResource(R.string.show_stats_desc),
        checked = settings.showStats,
    ) { v -> onUpdate { it.copy(showStats = v) } }
    ToggleRow(
        title = stringResource(R.string.auto_rotate),
        desc = stringResource(R.string.auto_rotate_desc),
        checked = settings.autoRotate,
    ) { v -> onUpdate { it.copy(autoRotate = v) } }
    ToggleRow(
        title = stringResource(R.string.auto_pip_all),
        desc = stringResource(R.string.auto_pip_all_desc),
        checked = settings.tabletAutoPip,
    ) { v -> onUpdate { it.copy(tabletAutoPip = v) } }
    if (settings.tabletAutoPip) {
        ToggleRow(
            title = stringResource(R.string.pip_force_landscape),
            desc = stringResource(R.string.pip_force_landscape_desc),
            checked = settings.pipForceLandscape,
        ) { v -> onUpdate { it.copy(pipForceLandscape = v) } }
    }
    PercentSliderRow(
        label = stringResource(R.string.floating_handle_opacity),
        value = settings.floatingHandleOpacity,
        min = Settings.FLOAT_OPACITY_MIN,
        max = Settings.FLOAT_OPACITY_MAX,
        step = Settings.FLOAT_OPACITY_STEP,
    ) { v -> onUpdate { it.copy(floatingHandleOpacity = v) } }
    Text(
        stringResource(R.string.session_menu_style),
        style = MaterialTheme.typography.bodyMedium,
        modifier = Modifier.padding(start = 24.dp, end = 24.dp, top = 6.dp, bottom = 4.dp),
    )
    FlowRow(Modifier.padding(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        SessionMenuStyle.entries.forEach { st ->
            FilterChip(
                selected = settings.sessionMenuStyle == st,
                onClick = { onUpdate { it.copy(sessionMenuStyle = st) } },
                label = {
                    Text(
                        stringResource(
                            if (st == SessionMenuStyle.FLOATING) R.string.session_menu_style_floating
                            else R.string.session_menu_style_sheet,
                        ),
                    )
                },
            )
        }
    }
    if (os == OsKind.WINDOWS) {
        ToggleRow(
            title = stringResource(R.string.adaptive_resolution),
            desc = stringResource(R.string.adaptive_resolution_desc),
            checked = adaptiveRes,
        ) { v -> session.setAdaptiveResolution(v) }
    }
    Text(
        stringResource(R.string.tv_scale),
        style = MaterialTheme.typography.bodyMedium,
        modifier = Modifier.padding(start = 24.dp, end = 24.dp, top = 8.dp, bottom = 4.dp),
    )
    FlowRow(Modifier.padding(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        ScaleMode.entries.forEach { m ->
            val labelRes = when (m) {
                ScaleMode.FIT -> R.string.tv_scale_fit
                ScaleMode.FILL -> R.string.tv_scale_fill
                ScaleMode.STRETCH -> R.string.tv_scale_stretch
            }
            FilterChip(
                selected = settings.phoneScale == m,
                onClick = {
                    if (m == ScaleMode.FIT) view.fit()
                    onUpdate { it.copy(phoneScale = m) }
                },
                label = { Text(stringResource(labelRes)) },
            )
        }
    }
    if (settings.phoneScale == ScaleMode.FIT) ScreenMarginPicker(session)
    if (view.zoomed) {
        MenuRow(stringResource(R.string.menu_fit), stringResource(R.string.menu_fit_desc)) {
            view.fit()
            onClose()
        }
    }

    HorizontalDivider(Modifier.padding(vertical = 8.dp, horizontal = 16.dp))
    Quality(session)

    if (displays.size > 1) {
        MenuSection(stringResource(R.string.menu_displays))
        Displays(session, onDone = onClose)
    }

    if (extend != null) {
        MenuSection(stringResource(R.string.extend_toggle))
        ExtendDisplay(session, os)
    }

    if (privacy != null) {
        MenuSection(stringResource(R.string.privacy_toggle))
        Privacy(session, os, settings, onUpdate)
    }
}

/** 分类 2：音频（声音开关、被控端静音、音画同步） */
@Composable
private fun AudioCategoryPage(session: RemoteSession) {
    val audioOn by session.audioOn.collectAsState()
    val muteHostOn by session.muteHostAudioOn.collectAsState()
    val avSyncOn by session.avSyncOn.collectAsState()
    ToggleRow(
        title = stringResource(R.string.play_audio),
        desc = stringResource(R.string.play_audio_desc),
        checked = audioOn,
    ) { v -> session.setAudio(v) }
    ToggleRow(
        title = stringResource(R.string.mute_host_audio),
        desc = stringResource(R.string.mute_host_audio_desc),
        checked = muteHostOn,
        enabled = audioOn,
    ) { v -> session.setMuteHostAudio(v) }
    ToggleRow(
        title = stringResource(R.string.av_sync),
        desc = stringResource(R.string.av_sync_desc),
        checked = avSyncOn,
        enabled = audioOn,
    ) { v -> session.setAvSync(v) }
}

/** 分类 3：鼠标与触控（操作方式、锁定鼠标、本地光标、类 macOS 触控板、外接鼠标滚轮、屏幕双指滑动） */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MouseTouchCategoryPage(
    session: RemoteSession,
    os: OsKind,
    mode: UiMode,
    settings: Settings,
    onMode: (UiMode) -> Unit,
    onUpdate: ((Settings) -> Settings) -> Unit,
    onPinScreen: () -> Unit,
) {
    val mouseLock by session.mouseLock.collectAsState()
    val lockable = os != OsKind.ANDROID && os != OsKind.IOS

    Row(Modifier.padding(horizontal = 16.dp, vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        ModeCard(Icons.Outlined.TouchApp, stringResource(R.string.mode_trackpad), stringResource(R.string.mode_trackpad_short), mode == UiMode.TRACKPAD, Modifier.weight(1f)) {
            onMode(UiMode.TRACKPAD)
        }
        ModeCard(
            Icons.Outlined.Smartphone,
            stringResource(R.string.mode_touch),
            stringResource(if (os == OsKind.ANDROID) R.string.mode_touch_phone_short else R.string.mode_touch_short),
            mode == UiMode.TOUCH,
            Modifier.weight(1f),
        ) { onMode(UiMode.TOUCH) }
    }
    Spacer(Modifier.height(6.dp))
    if (lockable) {
        ToggleRow(
            title = stringResource(if (mouseLock) R.string.menu_mouse_lock_on else R.string.menu_mouse_lock_off),
            desc = stringResource(R.string.menu_mouse_lock_desc),
            checked = mouseLock,
        ) { v -> session.mouseLock.value = v }
    }
    ToggleRow(
        title = stringResource(R.string.external_pointer_to_remote),
        desc = stringResource(
            if (settings.externalPointerToRemote) R.string.external_pointer_to_remote_on
            else R.string.external_pointer_to_remote_off,
        ),
        checked = settings.externalPointerToRemote,
    ) { v -> onUpdate { it.copy(externalPointerToRemote = v) } }
    ToggleRow(
        title = stringResource(R.string.local_cursor),
        desc = stringResource(R.string.local_cursor_desc),
        checked = settings.localCursor,
    ) { v -> onUpdate { it.copy(localCursor = v) } }

    MenuSection(stringResource(R.string.trackpad_section))
    MenuRow(
        stringResource(R.string.screen_pin),
        stringResource(R.string.screen_pin_desc),
        onPinScreen,
    )
    ToggleRow(
        title = stringResource(R.string.dual_edge_pin),
        desc = stringResource(R.string.dual_edge_pin_desc),
        checked = settings.dualEdgePin,
    ) { v -> onUpdate { it.copy(dualEdgePin = v) } }
    PercentSliderRow(
        label = stringResource(R.string.trackpad_sensitivity),
        value = settings.trackpadSensitivity,
        min = Settings.TRACKPAD_SENS_MIN,
        max = Settings.TRACKPAD_SENS_MAX,
        step = Settings.TRACKPAD_SENS_STEP,
    ) { v -> onUpdate { it.copy(trackpadSensitivity = v) } }
    ToggleRow(
        title = stringResource(R.string.three_finger_drag),
        desc = stringResource(R.string.three_finger_drag_desc),
        checked = settings.threeFingerDrag,
    ) { v -> onUpdate { it.copy(threeFingerDrag = v) } }
    ToggleRow(
        title = stringResource(R.string.two_finger_swipe_nav),
        desc = stringResource(R.string.two_finger_swipe_nav_desc),
        checked = settings.twoFingerSwipeNav,
    ) { v -> onUpdate { it.copy(twoFingerSwipeNav = v) } }
    ToggleRow(
        title = stringResource(R.string.pinch_remote_zoom),
        desc = stringResource(R.string.pinch_remote_zoom_desc),
        checked = settings.pinchRemoteZoom,
    ) { v -> onUpdate { it.copy(pinchRemoteZoom = v) } }

    MenuSection(stringResource(R.string.scroll_section_mouse))
    PercentSliderRow(
        label = stringResource(R.string.wheel_speed),
        value = settings.wheelSpeed,
        min = Settings.WHEEL_SPEED_MIN,
        max = Settings.WHEEL_SPEED_MAX,
        step = Settings.WHEEL_SPEED_STEP,
    ) { v -> onUpdate { it.copy(wheelSpeed = v) } }
    Text(
        stringResource(R.string.wheel_mode),
        style = MaterialTheme.typography.bodyMedium,
        modifier = Modifier.padding(start = 24.dp, end = 24.dp, top = 6.dp, bottom = 4.dp),
    )
    FlowRow(Modifier.padding(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        WheelMode.entries.forEach { m ->
            FilterChip(
                selected = settings.wheelMode == m,
                onClick = { onUpdate { it.copy(wheelMode = m) } },
                label = { Text(wheelModeName(m)) },
            )
        }
    }
    Text(
        wheelModeDesc(settings.wheelMode),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = 24.dp, vertical = 2.dp),
    )
    ToggleRow(
        title = stringResource(R.string.smooth_wheel),
        desc = stringResource(R.string.smooth_wheel_desc),
        checked = settings.smoothWheel,
    ) { v -> onUpdate { it.copy(smoothWheel = v) } }
    ToggleRow(
        title = stringResource(R.string.reverse_wheel),
        desc = stringResource(R.string.reverse_wheel_desc),
        checked = settings.reverseWheel,
    ) { v -> onUpdate { it.copy(reverseWheel = v) } }

    MenuSection(stringResource(R.string.scroll_section_touch))
    PercentSliderRow(
        label = stringResource(R.string.touch_scroll_speed),
        value = settings.touchScrollSpeed,
        min = Settings.TOUCH_SCROLL_MIN,
        max = Gestures.maxScrollPercent(LocalDensity.current.density, Settings.TOUCH_SCROLL_STEP),
        step = Settings.TOUCH_SCROLL_STEP,
    ) { v -> onUpdate { it.copy(touchScrollSpeed = v) } }
    ToggleRow(
        title = stringResource(R.string.touch_scroll_fling),
        desc = stringResource(R.string.touch_scroll_fling_desc),
        checked = settings.touchScrollFling,
    ) { v -> onUpdate { it.copy(touchScrollFling = v) } }
}

/** 分类 4：键盘与输入（物理键盘映射、剪贴板、Mac 互换 Ctrl/⌘、快捷键/系统操作） */
@Composable
private fun KeyboardCategoryPage(
    session: RemoteSession,
    os: OsKind,
    actions: List<SystemAction>,
    settings: Settings,
    hasUnlockCred: Boolean,
    autoUnlock: Boolean,
    onConfigureUnlock: () -> Unit,
    onUpdate: ((Settings) -> Settings) -> Unit,
    onSendCombo: (List<String>) -> Unit,
    onSendAction: (SystemAction) -> Unit,
    onClose: () -> Unit,
) {
    if (os == OsKind.WINDOWS || os == OsKind.MAC) {
        val title = stringResource(if (os == OsKind.MAC) R.string.mac_unlock_title else R.string.win_unlock_title)
        MenuSection(title)
        MenuRow(
            title = title,
            desc = stringResource(
                when {
                    hasUnlockCred && autoUnlock -> R.string.win_unlock_status_auto
                    hasUnlockCred -> R.string.win_unlock_status_manual
                    else -> R.string.win_unlock_status_off
                },
            ),
            onClick = onConfigureUnlock,
        )
    }

    MenuSection(stringResource(R.string.key_remap_section))
    ToggleRow(
        title = stringResource(R.string.auto_show_keyboard),
        desc = stringResource(R.string.auto_show_keyboard_desc),
        checked = settings.autoShowKeyboard,
    ) { v -> onUpdate { it.copy(autoShowKeyboard = v) } }
    AutoKeyboardChoice(settings, onUpdate)
    ToggleRow(
        title = stringResource(R.string.external_keyboard_to_remote),
        desc = stringResource(
            if (settings.externalKeyboardToRemote) R.string.external_keyboard_to_remote_on
            else R.string.external_keyboard_to_remote_off,
        ),
        checked = settings.externalKeyboardToRemote,
    ) { v -> onUpdate { it.copy(externalKeyboardToRemote = v) } }
    KeyRemapSection(settings = settings, onUpdate = onUpdate, horizontalPadding = 24)

    MenuSection(stringResource(R.string.menu_clipboard))
    ToggleRow(
        title = stringResource(R.string.transfer_enable_clip_sync),
        desc = stringResource(R.string.transfer_enable_clip_sync_desc),
        checked = settings.enableClipboardSync,
    ) { v -> onUpdate { it.copy(enableClipboardSync = v) } }
    ClipboardActions(session, onDone = onClose)

    val shortcuts = remember(os) { combos(os) }
    if (actions.isEmpty() && shortcuts.isEmpty()) return
    MenuSection(stringResource(R.string.menu_shortcuts))
    if (actions.isNotEmpty()) {
        SystemActions(actions, onSendAction)
    } else {
        if (os == OsKind.MAC) SwapCtrlCommand(session)
        Shortcuts(os, shortcuts, onSendCombo)
    }
}

/** 菜单二级页里的一节：分隔线加标题 */
@Composable
private fun MenuSection(title: String) {
    HorizontalDivider(Modifier.padding(vertical = 8.dp, horizontal = 16.dp))
    Text(
        title,
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(horizontal = 24.dp, vertical = 4.dp),
    )
}

/**
 * 百分比滑块（[min]..[max]，按 [step] 取整）。拖动时只改显示的值，松手才交给 [onChange]：
 * 设置每改一次就写一次文件，拖一下不该写几十次
 */
@Composable
private fun PercentSliderRow(label: String, value: Int, min: Int, max: Int, step: Int, onChange: (Int) -> Unit) {
    var shown by remember(value, min, max) { mutableIntStateOf(value.coerceIn(min, max)) }
    Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 4.dp)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            Text(label, style = MaterialTheme.typography.bodyMedium)
            Text(
                stringResource(R.string.percent, shown),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
            )
        }
        Slider(
            value = shown.toFloat(),
            onValueChange = { shown = snapPercent(it, min, max, step) },
            onValueChangeFinished = { if (shown != value) onChange(shown) },
            valueRange = min.toFloat()..max.toFloat(),
        )
    }
}

@Composable
private fun ToggleRow(title: String, desc: String, checked: Boolean, enabled: Boolean = true, onChange: (Boolean) -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(desc) },
        trailingContent = { YunshuSwitch(checked = checked, onCheckedChange = onChange, enabled = enabled) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .fillMaxWidth()
            .alpha(if (enabled) 1f else 0.45f)
            .clickable(enabled = enabled) { onChange(!checked) }
            .padding(horizontal = 8.dp),
    )
}

@Composable
private fun ClipboardActions(session: RemoteSession, onDone: () -> Unit) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    fun withText(f: (String) -> Unit) {
        val t = app.clipboard.read()
        if (t.isNullOrEmpty()) {
            android.widget.Toast.makeText(ctx, R.string.problem_no_clipboard_text, android.widget.Toast.LENGTH_SHORT).show()
        } else {
            f(t)
            onDone()
        }
    }
    MenuRow(stringResource(R.string.clipboard_send), stringResource(R.string.clipboard_send_desc)) {
        withText {
            session.sendClipboard(it)
            android.widget.Toast.makeText(ctx, R.string.clipboard_sent, android.widget.Toast.LENGTH_SHORT).show()
        }
    }
    MenuRow(stringResource(R.string.clipboard_type), stringResource(R.string.clipboard_type_desc)) {
        withText { session.typeText(it) }
    }
}

/**
 * 防窥模式：对方所有的显示器黑屏、键盘鼠标不起作用，只有控制端看得到、操作得了（和桌面版工具栏的盾牌菜单一样）。
 * 开关下面写着现在怎么样：正在打开、开着、没能打开的原因、开不了的原因
 */
@Composable
private fun Privacy(
    session: RemoteSession,
    os: OsKind,
    settings: Settings,
    onUpdate: ((Settings) -> Settings) -> Unit,
) {
    val state by session.privacyState.collectAsState()
    val detail by session.privacyDetail.collectAsState()
    // 会话断了：对方还没重新说（重连上了接着显示，要不要开着已经在握手里告诉它了）
    val s = state ?: run {
        Text(
            stringResource(R.string.session_reconnecting),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 24.dp, vertical = 12.dp),
        )
        return
    }
    val mac = os == OsKind.MAC
    val hint = when (s) {
        PrivacyState.UNAVAILABLE -> stringResource(if (mac) R.string.privacy_unavailable_mac else R.string.privacy_unavailable)
        PrivacyState.NOT_ALLOWED -> stringResource(R.string.privacy_not_allowed)
        PrivacyState.STARTING -> stringResource(if (mac) R.string.privacy_starting_mac else R.string.privacy_starting)
        PrivacyState.ON -> stringResource(R.string.privacy_on)
        PrivacyState.FAILED -> stringResource(R.string.privacy_failed, detail ?: "—")
        PrivacyState.OFF -> stringResource(if (mac) R.string.privacy_off_mac else R.string.privacy_off)
    }
    ListItem(
        headlineContent = { Text(stringResource(R.string.privacy_toggle)) },
        supportingContent = {
            Text(hint, color = if (s == PrivacyState.FAILED) MaterialTheme.colorScheme.error else Color.Unspecified)
        },
        trailingContent = { YunshuSwitch(checked = s.active, onCheckedChange = session::setPrivacy, enabled = s.usable) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .fillMaxWidth()
            .clickable(enabled = s.usable) { session.setPrivacy(!s.active) }
            .padding(horizontal = 8.dp),
    )
    ToggleRow(
        title = stringResource(R.string.auto_privacy),
        desc = stringResource(R.string.auto_privacy_desc),
        checked = settings.autoPrivacy,
    ) { v -> onUpdate { it.copy(autoPrivacy = v) } }
    if (s.usable) {
        HorizontalDivider(Modifier.padding(vertical = 8.dp, horizontal = 16.dp))
        Text(
            stringResource(R.string.privacy_note),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 24.dp, vertical = 4.dp),
        )
    }
}

/**
 * 扩展虚拟显示器（无线副屏）：在对方电脑上额外新建一块指定分辨率/比例的虚拟显示器，
 * 把当前 Android 设备当作无线副屏使用；断开连接后自动关闭并还原桌面。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ExtendDisplay(session: RemoteSession, os: OsKind) {
    val ctx = LocalContext.current
    val state by session.extendState.collectAsState()
    val display by session.extendDisplay.collectAsState()
    val detail by session.extendDetail.collectAsState()
    val currentSpec by session.extendSpec.collectAsState()
    val s = state ?: run {
        Text(
            stringResource(R.string.session_reconnecting),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 24.dp, vertical = 12.dp),
        )
        return
    }
    val cfg = LocalConfiguration.current
    val dm = ctx.resources.displayMetrics
    val defaultHz = remember(ctx, os) { if (os == OsKind.MAC) 60 else deviceMaxRefreshHz(ctx) }
    LaunchedEffect(session, cfg.orientation, cfg.screenWidthDp, cfg.screenHeightDp, dm.widthPixels, dm.heightPixels, defaultHz) {
        val (width, height) = session.windowPixels.value ?: (dm.widthPixels to dm.heightPixels)
        session.seedExtendSpec(VirtualDisplaySpec.matchScreen(width, height, hz = defaultHz))
    }
    val hint = when (s) {
        ExtendState.UNAVAILABLE -> stringResource(
            when (os) {
                OsKind.MAC -> R.string.extend_unavailable_mac
                OsKind.LINUX -> R.string.extend_unavailable_linux
                else -> R.string.extend_unavailable_windows
            },
        )
        ExtendState.NOT_ALLOWED -> stringResource(R.string.extend_not_allowed)
        ExtendState.STARTING -> stringResource(R.string.extend_starting)
        ExtendState.ON -> stringResource(R.string.extend_on_hz, display ?: "—", currentSpec.width, currentSpec.height, currentSpec.hz)
        ExtendState.FAILED -> stringResource(R.string.extend_failed, detail ?: "—")
        ExtendState.OFF -> stringResource(R.string.extend_off)
    }
    ListItem(
        headlineContent = { Text(stringResource(R.string.extend_toggle)) },
        supportingContent = {
            Text(hint, color = if (s == ExtendState.FAILED) MaterialTheme.colorScheme.error else Color.Unspecified)
        },
        trailingContent = {
            YunshuSwitch(
                checked = s.active,
                onCheckedChange = { on -> if (on) session.startSelectedDisplay() else session.setExtend(null) },
                enabled = s.usable,
            )
        },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .fillMaxWidth()
            .clickable(enabled = s.usable) {
                if (s.active) session.setExtend(null) else session.startSelectedDisplay()
            }
            .padding(horizontal = 8.dp),
    )
    if (s.usable) {
        ExtendSizePicker(session, os)
        if (os != OsKind.MAC) {
            Text(
                stringResource(R.string.extend_refresh_rate),
                style = MaterialTheme.typography.titleSmall,
                modifier = Modifier.padding(horizontal = 24.dp, vertical = 4.dp),
            )
            FlowRow(
                Modifier.padding(horizontal = 20.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                VirtualDisplaySpec.REFRESH_RATES.forEach { hz ->
                    FilterChip(
                        selected = currentSpec.hz == hz,
                        onClick = { session.setMonitorRefreshRate(hz) },
                        label = { Text(stringResource(R.string.hz_value, hz)) },
                    )
                }
            }
        }
    }
}

@Composable
private fun MenuRow(title: String, desc: String, onClick: () -> Unit) {
    Column(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 24.dp, vertical = 12.dp),
    ) {
        Text(title, style = MaterialTheme.typography.bodyLarge)
        Text(desc, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

// ───────────────────────────── 手势说明 ─────────────────────────────

private fun gestureList(mode: Gestures.Mode): List<Pair<Int, Int>> = when (mode) {
    Gestures.Mode.TRACKPAD -> listOf(
        R.string.g_slide to R.string.g_move_pointer,
        R.string.g_tap to R.string.g_left_click,
        R.string.g_long_press to R.string.g_right_click,
        R.string.g_tap_then_drag to R.string.g_drag,
        R.string.g_two_tap to R.string.g_right_click,
        R.string.g_two_slide to R.string.g_scroll,
        R.string.g_pinch to R.string.g_zoom,
        R.string.g_three_drag to R.string.g_three_drag_desc,
        R.string.g_four_swipe to R.string.g_four_swipe_desc,
        R.string.g_menu_keyboard to R.string.g_keyboard,
    )
    Gestures.Mode.TOUCH -> listOf(
        R.string.g_tap to R.string.g_click_there,
        R.string.g_long_press to R.string.g_right_click_there,
        R.string.g_slide to R.string.g_drag,
        R.string.g_two_slide to R.string.g_scroll,
        R.string.g_pinch to R.string.g_zoom_pan,
        R.string.g_two_tap to R.string.g_right_click,
        R.string.g_menu_keyboard to R.string.g_keyboard,
    )
    Gestures.Mode.PASSTHROUGH -> listOf(
        R.string.g_touch to R.string.g_same_as_phone,
        R.string.g_pinch to R.string.g_zoom_pan_local,
        R.string.g_nav_keys to R.string.g_nav_keys_desc,
        R.string.g_menu_keyboard to R.string.g_keyboard,
    )
    Gestures.Mode.MULTITOUCH -> listOf(
        R.string.g_touch to R.string.g_same_as_phone,
        R.string.g_fingers to R.string.g_fingers_desc,
        R.string.g_nav_keys to R.string.g_nav_keys_desc,
        R.string.g_menu_keyboard to R.string.g_keyboard,
    )
}

@Composable
private fun SessionInfoSection(session: RemoteSession) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val safety by session.safety.collectAsState()
    val stats by session.stats.collectAsState()
    val directDiag by session.directDiag.collectAsState()
    val retrying by session.directRetrying.collectAsState()
    val st = stats
    val isRelayed = session.directAddr == null && (st == null || (!st.direct && st.pathKind == PathKind.RELAY))
    val probing = retrying || directDiag?.stage in setOf("probing", "disco", "birthday")
    Column(Modifier.padding(horizontal = 24.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        safety?.let {
            Text(
                stringResource(R.string.session_safety, it),
                style = MaterialTheme.typography.bodyMedium,
            )
        }
        if (isRelayed) {
            FilledTonalButton(
                onClick = { session.retryDirect(auto = false) },
                enabled = !probing,
                shape = RoundedCornerShape(999.dp),
            ) {
                Icon(Icons.Outlined.Bolt, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text(stringResource(if (probing) R.string.p2p_retrying_direct else R.string.p2p_retry_direct))
            }
        }
        directDiag?.let { d ->
            val summary = d.summary()
            Text(
                summary,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier
                    .clip(RoundedCornerShape(6.dp))
                    .clickable {
                        app.clipboard.write(summary)
                        android.widget.Toast.makeText(ctx, R.string.p2p_diag_copied, android.widget.Toast.LENGTH_SHORT).show()
                    }
                    .padding(vertical = 4.dp),
            )
        }
    }
}

@Composable
private fun GestureHelp(mode: Gestures.Mode) {
    gestureList(mode).forEach { (g, a) ->
        Row(Modifier.padding(horizontal = 24.dp, vertical = 8.dp)) {
            Text(stringResource(g), style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold, modifier = Modifier.width(130.dp))
            Text(stringResource(a), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** 第一次用某种操作方式时的手势说明 */
@Composable
private fun GestureTips(mode: Gestures.Mode, onDone: () -> Unit) {
    Box(
        Modifier
            .fillMaxSize()
            .background(Color.Black.copy(alpha = 0.6f))
            .clickable(onClick = onDone),
        contentAlignment = Alignment.Center,
    ) {
        Surface(shape = RoundedCornerShape(24.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh, modifier = Modifier.widthIn(max = 420.dp).padding(24.dp)) {
            Column(Modifier.padding(vertical = 20.dp)) {
                Text(
                    stringResource(
                        when (mode) {
                            Gestures.Mode.TRACKPAD -> R.string.tips_trackpad
                            Gestures.Mode.TOUCH -> R.string.tips_touch
                            Gestures.Mode.PASSTHROUGH, Gestures.Mode.MULTITOUCH -> R.string.tips_passthrough
                        },
                    ),
                    style = MaterialTheme.typography.titleMedium,
                    modifier = Modifier.padding(horizontal = 24.dp),
                )
                Spacer(Modifier.height(8.dp))
                GestureHelp(mode)
                Text(
                    stringResource(R.string.tips_menu),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
                )
                Button(onClick = onDone, modifier = Modifier.align(Alignment.End).padding(horizontal = 20.dp)) {
                    Text(stringResource(R.string.got_it))
                }
            }
        }
    }
}

// ───────────────────────────── 键盘上方的特殊键 / 手机导航键 ─────────────────────────────

@Composable
private fun KeysBar(
    kb: KeyboardController,
    os: OsKind,
    compact: Boolean,
    onVirtualKeyboard: () -> Unit,
    onHide: () -> Unit,
    modifier: Modifier,
) {
    val isDark = LocalAirhandDark.current
    val meta = if (os == OsKind.MAC) "⌘" else if (os == OsKind.ANDROID) "◯" else "Win"
    Column(modifier.fillMaxWidth().background(Brand.keyBarBgColor(isDark))) {
        HorizontalDivider(thickness = 0.5.dp, color = Brand.keyBarDividerColor(isDark))
        Row(
            Modifier.fillMaxWidth().weight(1f),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                Modifier
                    .weight(1f)
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Key("Esc", compact) { kb.press("Escape") }
                Key("Tab", compact) { kb.press("Tab") }
                ModKey("Ctrl", kb, KeyboardController.Mod.CTRL, compact)
                ModKey(if (os == OsKind.MAC) "⌥" else "Alt", kb, KeyboardController.Mod.ALT, compact)
                ModKey("⇧", kb, KeyboardController.Mod.SHIFT, compact)
                ModKey(meta, kb, KeyboardController.Mod.META, compact)
                Key("←", compact) { kb.press("ArrowLeft") }
                Key("↑", compact) { kb.press("ArrowUp") }
                Key("↓", compact) { kb.press("ArrowDown") }
                Key("→", compact) { kb.press("ArrowRight") }
                Key("Del", compact) { kb.press("Delete") }
                Key("Home", compact) { kb.press("Home") }
                Key("End", compact) { kb.press("End") }
                Key("PgUp", compact) { kb.press("PageUp") }
                Key("PgDn", compact) { kb.press("PageDown") }
                for (i in 1..12) Key("F$i", compact) { kb.press("F$i") }
            }
            Box(
                Modifier
                    .width(1.dp)
                    .height(20.dp)
                    .background(Brand.keyBarDividerColor(isDark)),
            )
            // 键盘切换和收起固定在最右侧，滑到 F12 后也能直接切回虚拟键盘。
            Spacer(Modifier.width(6.dp))
            Key(stringResource(R.string.vi_keyboard), compact, accent = true, onClick = onVirtualKeyboard)
            IconButton(onClick = onHide, modifier = Modifier.size(if (compact) 36.dp else 44.dp)) {
                Icon(Icons.Outlined.KeyboardHide, stringResource(R.string.hide_keyboard), tint = Brand.hudIconTint(isDark))
            }
        }
    }
}

@Composable
private fun Key(label: String, compact: Boolean = false, accent: Boolean = false, onClick: () -> Unit) {
    val isDark = LocalAirhandDark.current
    val shape = RoundedCornerShape(9.dp)
    val colors = MaterialTheme.colorScheme
    Box(
        Modifier
            .widthIn(min = if (compact) 38.dp else 42.dp)
            .height(if (compact) 28.dp else 34.dp)
            .clip(shape)
            .background(if (accent) colors.primaryContainer else Brand.keyCapBgColor(isDark))
            .border(1.dp, if (accent) colors.primary.copy(alpha = .45f) else Brand.keyCapBorderColor(isDark), shape)
            .clickable(onClick = onClick)
            .padding(horizontal = if (compact) 8.dp else 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            color = if (accent) colors.onPrimaryContainer else Brand.keyCapTextColor(isDark),
            maxLines = 1,
            softWrap = false,
            fontSize = if (compact) 12.5.sp else 13.5.sp,
            fontWeight = FontWeight.Medium,
        )
    }
}

@Composable
private fun ModKey(label: String, kb: KeyboardController, m: KeyboardController.Mod, compact: Boolean = false) {
    val isDark = LocalAirhandDark.current
    val st = kb.state(m)
    val shape = RoundedCornerShape(9.dp)
    val accent = MaterialTheme.colorScheme.primary
    val bg by animateColorAsState(
        targetValue = when (st) {
            KeyboardController.Sticky.LOCK -> accent
            KeyboardController.Sticky.ONCE -> accent.copy(alpha = if (isDark) 0.42f else 0.18f)
            KeyboardController.Sticky.OFF -> Brand.keyCapBgColor(isDark)
        },
        animationSpec = tween(140),
        label = "modKeyBg",
    )
    val borderColor = when (st) {
        KeyboardController.Sticky.LOCK -> if (isDark) Color.White.copy(alpha = 0.72f) else accent
        KeyboardController.Sticky.ONCE -> accent.copy(alpha = 0.85f)
        KeyboardController.Sticky.OFF -> Brand.keyCapBorderColor(isDark)
    }
    val textColor = when (st) {
        KeyboardController.Sticky.LOCK -> Color.White
        KeyboardController.Sticky.ONCE -> if (isDark) Color.White else accent
        KeyboardController.Sticky.OFF -> Brand.keyCapTextColor(isDark)
    }
    Box(
        Modifier
            .widthIn(min = if (compact) 42.dp else 46.dp)
            .height(if (compact) 28.dp else 34.dp)
            .clip(shape)
            .background(bg)
            .border(if (st == KeyboardController.Sticky.LOCK) 1.5.dp else 1.dp, borderColor, shape)
            .clickable { kb.toggle(m) }
            .padding(horizontal = if (compact) 8.dp else 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            color = textColor,
            fontSize = if (compact) 12.5.sp else 13.5.sp,
            fontWeight = if (st != KeyboardController.Sticky.OFF) FontWeight.SemiBold else FontWeight.Medium,
        )
    }
}

/** 控制手机时的返回 / 主页 / 最近任务（对方能执行哪些就显示哪些） */
@Composable
private fun AndroidNavBar(actions: List<SystemAction>, onAction: (SystemAction) -> Unit, modifier: Modifier) {
    val isDark = LocalAirhandDark.current
    Row(
        modifier
            .fillMaxWidth()
            .background(if (isDark) Color.Black else MaterialTheme.colorScheme.surfaceContainer)
            .windowInsetsPadding(WindowInsets.navigationBars),
        horizontalArrangement = Arrangement.SpaceEvenly,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        for (a in actions) {
            val symbol = when (a) {
                SystemAction.BACK -> "◁"
                SystemAction.HOME -> "○"
                else -> "▢"
            }
            NavKey(symbol, actionLabel(a)) { onAction(a) }
        }
    }
}

@Composable
private fun NavKey(symbol: String, desc: String, onClick: () -> Unit) {
    val isDark = LocalAirhandDark.current
    Box(
        Modifier
            .size(width = 72.dp, height = 44.dp)
            .clip(RoundedCornerShape(22.dp))
            .clickable(onClickLabel = desc, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(symbol, color = Brand.hudTextPrimary(isDark), fontSize = 22.sp)
    }
}

@Composable
private fun NoticePill(text: String, onDismiss: () -> Unit) {
    val isDark = LocalAirhandDark.current
    val warnTint = Brand.warnText(isDark)
    AnimatedVisibility(true, enter = fadeIn(), exit = fadeOut()) {
        Surface(
            shape = RoundedCornerShape(18.dp),
            color = Brand.noticeBgColor(isDark),
            border = BorderStroke(1.dp, warnTint.copy(alpha = 0.45f)),
            shadowElevation = 8.dp,
        ) {
            Row(Modifier.padding(start = 12.dp, top = 7.dp, bottom = 7.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.WarningAmber, null, tint = warnTint, modifier = Modifier.size(17.dp))
                Spacer(Modifier.width(8.dp))
                Text(text, color = Brand.noticeTextColor(isDark), style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f, fill = false))
                IconButton(onClick = onDismiss, modifier = Modifier.size(30.dp)) {
                    Icon(Icons.Outlined.Close, stringResource(R.string.close), tint = Brand.noticeTextColor(isDark).copy(alpha = 0.78f), modifier = Modifier.size(15.dp))
                }
            }
        }
    }
}

@Composable
private fun DropCategoryPage(session: RemoteSession) {
    val airhandApp = AirhandApp.instance
    val settings by airhandApp.settings.flow.collectAsState()
    val dropState by airhandApp.scandrop.state.collectAsState()
    val history by TransferHistory.items.collectAsState()
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val originalQuality = settings.dropOriginalQuality
    val autoPaste = settings.dropAutoPaste

    // 双通道切换：0 = 当前远控直传（免配对），1 = ScanDrop 加密房间
    var channel by remember { mutableIntStateOf(0) }
    var pendingCamUri by remember { mutableStateOf<android.net.Uri?>(null) }
    var burstMode by remember { mutableStateOf(false) }
    val burstUris = remember { mutableStateListOf<android.net.Uri>() }
    var textDraft by remember { mutableStateOf("") }
    var sendingText by remember { mutableStateOf<String?>(null) }
    var optionsExpanded by remember { mutableStateOf(false) }
    var showRoomQr by remember { mutableStateOf(false) }
    var showExplorer by remember { mutableStateOf(false) }
    var showTerminalCwd by remember { mutableStateOf<String?>(null) }
    var showTerminal by remember { mutableStateOf(false) }
    var historyFilter by remember { mutableIntStateOf(0) } // 0=全部 1=已收 2=已发

    val useScanDrop = channel == 1
    val canSendCurrent = if (useScanDrop) dropState.wsConnected else session.canOfferFiles()

    fun sendUris(uris: List<android.net.Uri>, batchDir: String?, forceOriginal: Boolean = false) {
        if (uris.isEmpty()) return
        if (useScanDrop) {
            if (!dropState.wsConnected) {
                android.widget.Toast.makeText(ctx, R.string.clip_files_no_target, android.widget.Toast.LENGTH_SHORT).show()
                return
            }
            sendingText = ctx.getString(R.string.drop_sending_files, uris.size)
            airhandApp.scandrop.sendUris(ctx, uris) { sent ->
                scope.launch(kotlinx.coroutines.Dispatchers.Main) {
                    sendingText = null
                    android.widget.Toast.makeText(
                        ctx,
                        if (sent > 0) R.string.drop_sent else R.string.drop_sending_failed,
                        android.widget.Toast.LENGTH_SHORT,
                    ).show()
                }
            }
            return
        }
        sendingText = ctx.getString(R.string.drop_sending_files, uris.size)
        scope.launch(kotlinx.coroutines.Dispatchers.IO) {
            val ok = ClipFiles.offerAnyDropUris(
                context = ctx,
                uris = uris,
                originalQuality = forceOriginal || originalQuality,
                autoPaste = autoPaste,
                batchDir = batchDir,
            ) { files, hint -> session.offerFiles(files, hint) }
            kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Main) {
                sendingText = null
                android.widget.Toast.makeText(
                    ctx,
                    if (ok) R.string.drop_sent else R.string.drop_sending_failed,
                    android.widget.Toast.LENGTH_SHORT,
                ).show()
            }
        }
    }

    val scanDropQr = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { res ->
        if (res.resultCode != android.app.Activity.RESULT_OK) return@rememberLauncherForActivityResult
        val raw = res.data?.getStringExtra(QrScannerActivity.EXTRA_QR_RESULT)?.trim().orEmpty()
        if (raw.isEmpty()) return@rememberLauncherForActivityResult
        when (val inv = QrInvite.parse(raw)) {
            is AirhandInvite.ScanDropRoom -> {
                airhandApp.scandrop.joinScannedRoom(inv) { error ->
                    if (error == null) channel = 1
                    val message = error ?: ctx.getString(R.string.scandrop_joined_notice, inv.roomId)
                    android.widget.Toast.makeText(ctx, message, android.widget.Toast.LENGTH_SHORT).show()
                }
            }
            is AirhandInvite.ScanDropServer -> {
                if (BuildConfig.LOCK_SERVERS || BuildConfig.AUTH_URL.isNotBlank()) {
                    android.widget.Toast.makeText(ctx, R.string.qr_invalid, android.widget.Toast.LENGTH_SHORT).show()
                    return@rememberLauncherForActivityResult
                }
                airhandApp.updateSettings(skipAutoSync = true) { it.copy(scandropUrl = inv.url) }
                android.widget.Toast.makeText(ctx, R.string.qr_scandrop_imported, android.widget.Toast.LENGTH_SHORT).show()
            }
            else -> {
                android.widget.Toast.makeText(ctx, R.string.qr_invalid, android.widget.Toast.LENGTH_SHORT).show()
            }
        }
    }

    val takePicture = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { ok ->
        val uri = pendingCamUri
        pendingCamUri = null
        if (ok && uri != null) {
            if (burstMode) {
                burstUris.add(uri)
            } else {
                sendUris(listOf(uri), null)
            }
        }
    }

    val pickAnyFiles = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isNotEmpty()) {
            val batch = if (uris.size > 1) {
                java.text.SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(java.util.Date())
            } else null
            sendUris(uris, batch, forceOriginal = true)
        }
    }

    val pickGallery = rememberLauncherForActivityResult(ActivityResultContracts.GetMultipleContents()) { uris ->
        if (uris.isNotEmpty()) {
            val batch = if (uris.size > 1) {
                java.text.SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(java.util.Date())
            } else null
            sendUris(uris, batch)
        }
    }

    fun launchCameraNow(isBurst: Boolean) {
        burstMode = isBurst
        val file = ClipFiles.newCameraDropFile(ctx)
        val uri = ClipFiles.cameraDropUri(ctx, file)
        pendingCamUri = uri
        runCatching { takePicture.launch(uri) }.onFailure {
            pendingCamUri = null
            android.widget.Toast.makeText(ctx, R.string.qr_scanner_camera_denied, android.widget.Toast.LENGTH_SHORT).show()
        }
    }

    var pendingBurstAfterPerm by remember { mutableStateOf<Boolean?>(null) }
    val requestCameraPerm = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val burst = pendingBurstAfterPerm
        pendingBurstAfterPerm = null
        if (granted && burst != null) {
            launchCameraNow(burst)
        } else if (!granted) {
            android.widget.Toast.makeText(ctx, R.string.qr_scanner_camera_denied, android.widget.Toast.LENGTH_SHORT).show()
        }
    }

    fun launchCamera(isBurst: Boolean) {
        val granted = androidx.core.content.ContextCompat.checkSelfPermission(
            ctx,
            android.Manifest.permission.CAMERA,
        ) == android.content.pm.PackageManager.PERMISSION_GRANTED
        if (granted) {
            launchCameraNow(isBurst)
        } else {
            pendingBurstAfterPerm = isBurst
            requestCameraPerm.launch(android.Manifest.permission.CAMERA)
        }
    }

    val filteredHistory = remember(history, historyFilter) {
        when (historyFilter) {
            1 -> history.filter { !it.outgoing }
            2 -> history.filter { it.outgoing }
            else -> history
        }
    }

    Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        // 顶部通道分段切换：远控直传（默认免配对） / ScanDrop 房间
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(
                selected = !useScanDrop,
                onClick = { channel = 0 },
                label = { Text(stringResource(R.string.drop_channel_remote)) },
                leadingIcon = {
                    Box(
                        Modifier
                            .size(8.dp)
                            .clip(CircleShape)
                            .background(if (session.canOfferFiles()) Brand.good else Brand.warn),
                    )
                },
                modifier = Modifier.weight(1f),
            )
            FilterChip(
                selected = useScanDrop,
                onClick = { channel = 1 },
                label = { Text(stringResource(R.string.drop_channel_scandrop)) },
                leadingIcon = {
                    Box(
                        Modifier
                            .size(8.dp)
                            .clip(CircleShape)
                            .background(
                                when {
                                    dropState.connected -> Brand.good
                                    dropState.wsConnected -> Brand.c3
                                    else -> MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f)
                                },
                            ),
                    )
                },
                modifier = Modifier.weight(1f),
            )
        }

        // 通道状态卡
        if (!useScanDrop) {
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.45f),
                border = BorderStroke(1.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.28f)),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        stringResource(R.string.transfer_direct_badge),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onPrimaryContainer,
                        modifier = Modifier.weight(1f),
                    )
                    if (session.os != OsKind.ANDROID && session.os != OsKind.IOS) {
                        TextButton(
                            onClick = { showExplorer = true },
                            contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                            modifier = Modifier.height(30.dp),
                        ) {
                            Icon(Icons.Outlined.FolderOpen, null, Modifier.size(15.dp))
                            Spacer(Modifier.width(4.dp))
                            Text(stringResource(R.string.explorer_title), style = MaterialTheme.typography.labelSmall)
                        }
                    }
                    TextButton(
                        onClick = {
                            if (session.openScanDrop()) {
                                android.widget.Toast.makeText(ctx, R.string.drop_scandrop_sent, android.widget.Toast.LENGTH_SHORT).show()
                            }
                        },
                        contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                        modifier = Modifier.height(30.dp),
                    ) {
                        Text(stringResource(R.string.drop_scandrop_open_pc), style = MaterialTheme.typography.labelSmall)
                    }
                }
            }

            if (showExplorer || showTerminal) {
                val sessionDev = remember(session.code) {
                    airhandApp.devices.get(session.code) ?: app.airhand.android.data.SavedDevice(
                        code = session.code,
                        alias = null,
                        hostName = session.hostName.value,
                        hostOs = session.hostOs.value,
                        resume = null,
                        hostKey = session.hostKey,
                        lastUsed = System.currentTimeMillis(),
                    )
                }
                if (showExplorer) {
                    app.airhand.android.ui.RemoteExplorerDialog(
                        device = sessionDev,
                        onDismiss = { showExplorer = false },
                        onOpenTerminal = { cwd ->
                            showExplorer = false
                            showTerminalCwd = cwd.ifBlank { null }
                            showTerminal = true
                        },
                    )
                }
                if (showTerminal) {
                    app.airhand.android.ui.RemoteTerminalDialog(
                        device = sessionDev,
                        initialCwd = showTerminalCwd,
                        onDismiss = { showTerminal = false },
                    )
                }
            }
        } else {
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.85f),
                border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f)),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (dropState.active) {
                        val sdStatus = when {
                            dropState.connected -> stringResource(
                                R.string.scandrop_status_connected,
                                dropState.peerName ?: "${dropState.peerCount}",
                            )
                            dropState.wsConnected -> stringResource(R.string.scandrop_status_waiting, dropState.roomId)
                            else -> stringResource(R.string.scandrop_status_connecting)
                        }
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(sdStatus, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                if (dropState.baseUrl.isNotBlank()) {
                                    Text(
                                        dropState.baseUrl,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                            if (dropState.qrUrl.isNotBlank()) {
                                IconButton(onClick = { showRoomQr = true }, modifier = Modifier.size(34.dp)) {
                                    Icon(Icons.Outlined.QrCode2, stringResource(R.string.scandrop_share_room_qr), Modifier.size(18.dp))
                                }
                            }
                            TextButton(
                                onClick = { airhandApp.scandrop.disconnect(userInitiated = true) },
                                contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                            ) {
                                Text(stringResource(R.string.scandrop_disconnect), color = MaterialTheme.colorScheme.error)
                            }
                        }
                        dropState.error?.let { err ->
                            Text(err, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
                        }
                    } else {
                        Text(
                            stringResource(R.string.drop_scandrop_not_connected),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(
                                onClick = { scanDropQr.launch(android.content.Intent(ctx, QrScannerActivity::class.java)) },
                                shape = RoundedCornerShape(12.dp),
                                modifier = Modifier.weight(1f),
                            ) {
                                Icon(Icons.Outlined.QrCodeScanner, null, Modifier.size(16.dp))
                                Spacer(Modifier.width(5.dp))
                                Text(stringResource(R.string.scandrop_scan_join), maxLines = 1)
                            }
                            if (settings.scandropUrl.isNotBlank()) {
                                OutlinedButton(
                                    onClick = { showRoomQr = true },
                                    shape = RoundedCornerShape(12.dp),
                                    modifier = Modifier.weight(1f),
                                ) {
                                    Icon(Icons.Outlined.QrCode2, null, Modifier.size(16.dp))
                                    Spacer(Modifier.width(5.dp))
                                    Text(stringResource(R.string.scandrop_share_room_qr), maxLines = 1)
                                }
                            } else {
                                OutlinedButton(
                                    onClick = {
                                        if (session.openScanDrop()) {
                                            android.widget.Toast.makeText(ctx, R.string.drop_scandrop_sent, android.widget.Toast.LENGTH_SHORT).show()
                                        }
                                    },
                                    shape = RoundedCornerShape(12.dp),
                                    modifier = Modifier.weight(1f),
                                ) {
                                    Text(stringResource(R.string.drop_scandrop_open_pc), maxLines = 1)
                                }
                            }
                        }
                    }
                }
            }
        }

        // 进行中进度提示
        val activeBusy = sendingText ?: dropState.busyText
        if (activeBusy != null) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(MaterialTheme.colorScheme.primary.copy(alpha = 0.12f))
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                CircularProgressIndicator(Modifier.size(15.dp), strokeWidth = 2.dp)
                Text(activeBusy, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
            }
        }

        // 核心 2×2 快捷动作：发文件 / 相册 / 拍照 / 发剪贴板
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(
                onClick = { pickAnyFiles.launch(arrayOf("*/*")) },
                enabled = canSendCurrent,
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.weight(1f).height(44.dp),
            ) {
                Icon(Icons.Outlined.UploadFile, null, Modifier.size(17.dp))
                Spacer(Modifier.width(6.dp))
                Text(stringResource(R.string.transfer_send_any_file), maxLines = 1)
            }
            OutlinedButton(
                onClick = { pickGallery.launch("image/*") },
                enabled = canSendCurrent,
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.weight(1f).height(44.dp),
            ) {
                Icon(Icons.Outlined.PhotoLibrary, null, Modifier.size(17.dp))
                Spacer(Modifier.width(6.dp))
                Text(stringResource(R.string.drop_gallery), maxLines = 1)
            }
        }

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(
                onClick = { launchCamera(false) },
                enabled = canSendCurrent,
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.weight(1f).height(42.dp),
            ) {
                Icon(Icons.Outlined.PhotoCamera, null, Modifier.size(16.dp))
                Spacer(Modifier.width(5.dp))
                Text(stringResource(R.string.drop_single_shot), maxLines = 1)
            }
            OutlinedButton(
                onClick = { launchCamera(true) },
                enabled = canSendCurrent,
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.weight(1f).height(42.dp),
            ) {
                Text(stringResource(R.string.drop_burst_shot, burstUris.size), maxLines = 1)
            }
        }
        if (burstUris.isNotEmpty()) {
            Button(
                onClick = {
                    val list = burstUris.toList()
                    burstUris.clear()
                    burstMode = false
                    val batch = java.text.SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(java.util.Date())
                    sendUris(list, batch)
                },
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(stringResource(R.string.drop_burst_finish, burstUris.size))
            }
        }

        // 发送文字 + 剪贴板一键发（受设置开关控制，保留完整逻辑）
        if (settings.enableTextLinkSend) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = textDraft,
                    onValueChange = { textDraft = it },
                    placeholder = { Text(stringResource(R.string.transfer_text_placeholder)) },
                    singleLine = true,
                    enabled = canSendCurrent,
                    shape = RoundedCornerShape(14.dp),
                    modifier = Modifier.weight(1f),
                )
                Button(
                    enabled = canSendCurrent && textDraft.isNotBlank(),
                    shape = RoundedCornerShape(14.dp),
                    onClick = {
                        if (!airhandApp.settings.value.enableTextLinkSend) return@Button
                        val msg = textDraft.trim()
                        if (msg.isNotEmpty()) {
                            if (useScanDrop) {
                                if (airhandApp.scandrop.sendText(msg)) {
                                    textDraft = ""
                                    android.widget.Toast.makeText(ctx, R.string.clipboard_sent, android.widget.Toast.LENGTH_SHORT).show()
                                }
                            } else {
                                session.sendClipboard(msg)
                                TransferHistory.record(
                                    kind = TransferHistory.Kind.TEXT,
                                    outgoing = true,
                                    title = ctx.getString(
                                        if (TransferHistory.isPureUrl(msg)) R.string.transfer_hist_url
                                        else R.string.transfer_hist_text,
                                    ),
                                    preview = msg.replace('\n', ' ').take(120),
                                    source = TransferHistory.Source.REMOTE,
                                    fullText = msg,
                                )
                                textDraft = ""
                                android.widget.Toast.makeText(ctx, R.string.clipboard_sent, android.widget.Toast.LENGTH_SHORT).show()
                            }
                        }
                    },
                ) {
                    Text(stringResource(R.string.transfer_send_text))
                }
            }
        }

        if (settings.enableClipboardSync) {
            OutlinedButton(
                enabled = canSendCurrent,
                shape = RoundedCornerShape(14.dp),
                onClick = {
                    if (!airhandApp.settings.value.enableClipboardSync) return@OutlinedButton
                    val clip = airhandApp.clipboard.read()
                    if (clip.isNullOrEmpty()) {
                        android.widget.Toast.makeText(ctx, R.string.problem_no_clipboard_text, android.widget.Toast.LENGTH_SHORT).show()
                    } else if (useScanDrop) {
                        if (airhandApp.scandrop.sendText(clip)) {
                            android.widget.Toast.makeText(ctx, R.string.clipboard_sent, android.widget.Toast.LENGTH_SHORT).show()
                        }
                    } else {
                        session.sendClipboard(clip)
                        TransferHistory.record(
                            kind = TransferHistory.Kind.TEXT,
                            outgoing = true,
                            title = ctx.getString(R.string.transfer_hist_clipboard),
                            preview = clip.replace('\n', ' ').take(120),
                            source = TransferHistory.Source.REMOTE,
                            fullText = clip,
                        )
                        android.widget.Toast.makeText(ctx, R.string.clipboard_sent, android.widget.Toast.LENGTH_SHORT).show()
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Icon(Icons.Outlined.ContentPaste, null, Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text(stringResource(R.string.transfer_send_clipboard))
            }
        }

        // 传输记录与筛选（全部 / 已收 / 已发）
        HorizontalDivider(Modifier.padding(vertical = 2.dp), color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f))
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                stringResource(R.string.transfer_history_title, history.size),
                style = MaterialTheme.typography.titleSmall,
                color = MaterialTheme.colorScheme.primary,
                modifier = Modifier.weight(1f),
            )
            IconButton(
                onClick = {
                    if (!ClipFiles.openDownloadsFolder(ctx)) {
                        android.widget.Toast.makeText(ctx, R.string.transfer_cannot_open, android.widget.Toast.LENGTH_SHORT).show()
                    }
                },
                modifier = Modifier.size(34.dp),
            ) {
                Icon(Icons.Outlined.FolderOpen, stringResource(R.string.transfer_open_downloads), Modifier.size(18.dp))
            }
            if (history.isNotEmpty()) {
                TextButton(
                    onClick = {
                        TransferHistory.clear()
                        android.widget.Toast.makeText(ctx, R.string.transfer_history_cleared, android.widget.Toast.LENGTH_SHORT).show()
                    },
                ) {
                    Text(stringResource(R.string.transfer_history_clear), color = MaterialTheme.colorScheme.error)
                }
            }
        }
        if (history.isNotEmpty()) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = historyFilter == 0,
                    onClick = { historyFilter = 0 },
                    label = { Text(stringResource(R.string.transfer_filter_all)) },
                )
                FilterChip(
                    selected = historyFilter == 1,
                    onClick = { historyFilter = 1 },
                    label = { Text(stringResource(R.string.transfer_filter_in)) },
                )
                FilterChip(
                    selected = historyFilter == 2,
                    onClick = { historyFilter = 2 },
                    label = { Text(stringResource(R.string.transfer_filter_out)) },
                )
            }
        }
        if (filteredHistory.isEmpty()) {
            Text(
                stringResource(R.string.transfer_history_empty),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(vertical = 4.dp),
            )
        } else {
            filteredHistory.take(12).forEach { rec ->
                TransferRecordCard(rec)
            }
        }

        // 折叠高级传输选项
        HorizontalDivider(Modifier.padding(vertical = 2.dp), color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f))
        Row(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(10.dp))
                .clickable { optionsExpanded = !optionsExpanded }
                .padding(horizontal = 4.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                stringResource(R.string.transfer_more_options),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.weight(1f),
            )
            Icon(
                if (optionsExpanded) Icons.Outlined.ExpandLess else Icons.Outlined.ExpandMore,
                null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        if (optionsExpanded) {
            ToggleRow(
                title = stringResource(R.string.transfer_enable_clip_sync),
                desc = stringResource(R.string.transfer_enable_clip_sync_desc),
                checked = settings.enableClipboardSync,
            ) { v -> airhandApp.updateSettings { it.copy(enableClipboardSync = v) } }
            ToggleRow(
                title = stringResource(R.string.transfer_notif_pin),
                desc = stringResource(R.string.transfer_notif_pin_desc),
                checked = settings.transferNotificationPinned,
            ) { v -> airhandApp.updateSettings { it.copy(transferNotificationPinned = v) } }
            ToggleRow(
                title = stringResource(R.string.drop_original_quality),
                desc = stringResource(R.string.drop_original_quality_desc),
                checked = originalQuality,
            ) { v -> airhandApp.updateSettings { it.copy(dropOriginalQuality = v) } }
            ToggleRow(
                title = stringResource(R.string.drop_auto_paste),
                desc = stringResource(R.string.drop_auto_paste_desc),
                checked = autoPaste,
            ) { v -> airhandApp.updateSettings { it.copy(dropAutoPaste = v) } }
        }
    }

    if (showRoomQr) {
        ScanDropRoomDialog { showRoomQr = false }
    }
}
