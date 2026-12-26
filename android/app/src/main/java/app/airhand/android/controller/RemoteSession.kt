package app.airhand.android.controller

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Color
import android.os.Build
import android.os.SystemClock
import android.util.Log
import android.view.Surface
import android.view.WindowManager
import app.airhand.android.AirhandApp
import app.airhand.android.core.ClipFiles
import app.airhand.android.core.Code
import app.airhand.android.core.Codec
import app.airhand.android.core.DecoderStats
import app.airhand.android.core.DirectDiag
import app.airhand.android.core.DisplayInfo
import app.airhand.android.core.EncoderInfo
import app.airhand.android.core.ExtendState
import app.airhand.android.core.HostHello
import app.airhand.android.core.Native
import app.airhand.android.core.Notice
import app.airhand.android.core.OsKind
import app.airhand.android.ui.session.PowerEligibility
import app.airhand.android.core.PathKind
import app.airhand.android.core.PipelineStages
import app.airhand.android.core.Preset
import app.airhand.android.core.PrivacyState
import app.airhand.android.core.Problem
import app.airhand.android.core.Quality
import app.airhand.android.core.ServerState
import app.airhand.android.core.StageMetric
import app.airhand.android.core.Stats
import app.airhand.android.core.SystemAction
import app.airhand.android.R
import app.airhand.android.core.TransferHistory
import app.airhand.android.core.VirtualDisplaySpec
import app.airhand.android.core.optStringOrNull
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/**
 * 远端光标：形状由被控端发来，位置由本机决定（触控板模式下本机画出来）。
 * 隐藏了（游戏里转视角等）时鼠标改发相对移动（见 [Input.delta]）；
 * [inFrame]：已经画在画面里了（对方拖动、缩放窗口等），鼠标照常用绝对坐标，本机画不画看设置（Settings.localCursor）
 */
data class CursorState(
    val visible: Boolean = true,
    val bitmap: Bitmap? = null,
    val hotX: Int = 0,
    val hotY: Int = 0,
    val inFrame: Boolean = false,
)

/**
 * 一个远程会话（看 / 操作一台设备）。连接、断线重连、等对方上线都在这里，界面只观察 [phase] 等状态。
 *
 * * 第一次连接失败（控制码不对、对方不在线、要配对码……）：[Phase.Failed]，回到首页显示原因；
 * * 连上之后断了：带着重连凭证自动重连（[Phase.Reconnecting]）；对方离线了就等它上线（[Phase.WaitingHost]）；
 * * 对方断开了我们 / 换了控制码：[Phase.Ended]，不再重连。
 *
 * 开始会话时把设备（和重连凭证）记进"我的设备"，下次点一下就能连；对方不在线时也能等它上线。
 */
class RemoteSession(
    private val app: AirhandApp,
    val code: String,
    resume: String?,
    /** 只看画面（电视 / 仅观看模式）：不发送任何输入 */
    initialViewOnly: Boolean,
    /** 之前记下的对方公钥（我的设备）：只认它，对不上是 hostKeyChanged。null：第一次连 */
    hostKey: String? = null,
    /** 配对码（对方要求配对、或者对方的身份变了要重新配对时用户输入的），只用于这一次连接 */
    pairing: String? = null,
    /** 无线副屏模式：直接建立并显示对方的扩展虚拟显示器，不进远程控制界面、不显示虚拟鼠标、由对方把真实鼠标画进画面 */
    val monitorMode: Boolean = false,
    initialExtend: VirtualDisplaySpec? = null,
    /** 零中转直连地址（ip[:port] 或 *.ts.net）：非空时走无中转直连握手 */
    val directAddr: String? = null,
    /** 轻量后台仅传文件通道：仅建立 E2EE 控制/文件流，不启用视频解码、音频与唤醒 */
    val transferOnly: Boolean = false,
) {
    sealed interface Phase {
        data object Connecting : Phase
        data object Live : Phase
        data class Reconnecting(val reason: Problem) : Phase
        data class WaitingHost(val reason: Problem?) : Phase
        data class Failed(val reason: Problem) : Phase
        data class Ended(val reason: Problem) : Phase
        data object Closed : Phase
    }

    /** 首帧前的分阶段连接状态（不透明遮罩层展示：连接中 → 协商参数 → 准备显示器 → 等待首帧 → 优化直连与画面） */
    enum class ConnectStage {
        CONNECTING,
        NEGOTIATING,
        PREPARING_DISPLAY,
        WAITING_FIRST_FRAME,
        OPTIMIZING_STREAM,
    }

    private val client = app.controller
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    private val _phase = MutableStateFlow<Phase>(Phase.Connecting)
    val phase: StateFlow<Phase> = _phase.asStateFlow()
    val canResume: Boolean
        get() = when (phase.value) {
            is Phase.Failed, is Phase.Ended, Phase.Closed -> false
            else -> true
        }

    private val _viewOnly = MutableStateFlow(initialViewOnly)
    val viewOnlyState: StateFlow<Boolean> = _viewOnly.asStateFlow()
    val viewOnly: Boolean get() = _viewOnly.value

    fun setViewOnly(on: Boolean) {
        if (monitorMode) return
        if (_viewOnly.value == on) return
        _viewOnly.value = on
        if (on) sender.resetHeldInput()
        syncClipboardPolicy()
    }

    private val _connectStage = MutableStateFlow(ConnectStage.CONNECTING)
    val connectStage: StateFlow<ConnectStage> = _connectStage.asStateFlow()

    private val saved = app.devices.get(code)
    val hostName = MutableStateFlow(saved?.title() ?: "")
    val hostOs = MutableStateFlow(saved?.hostOs ?: "")
    val hello = MutableStateFlow<HostHello?>(null)
    val displays = MutableStateFlow<List<DisplayInfo>>(emptyList())
    val currentDisplay = MutableStateFlow(0)
    val encoder = MutableStateFlow<EncoderInfo?>(null)
    val stats = MutableStateFlow<Stats?>(null)
    val decoderStats = MutableStateFlow<DecoderStats?>(null)
    val directDiag = MutableStateFlow<DirectDiag?>(null)
    val directRetrying = MutableStateFlow(false)
    @Volatile private var lastDirectRetryAtMs = 0L
    @Volatile private var lastNetworkChangeMs = -5_000L

    /** 被控端的提示，按类别（capture / audio / permissions / other）各保留一条 */
    val notices = MutableStateFlow<Map<String, Notice>>(emptyMap())
    val videoSize = MutableStateFlow<Pair<Int, Int>?>(null)
    private val _frameReady = MutableStateFlow(false)
    val frameReady: StateFlow<Boolean> = _frameReady.asStateFlow()
    /** MonitorSession 使用的首帧就绪别名 */
    val frameRendered: StateFlow<Boolean> get() = frameReady

    private val settleLock = Any()
    private val videoBufPool = ArrayBlockingQueue<ByteBuffer>(8).apply {
        repeat(8) { offer(ByteBuffer.allocateDirect(512 * 1024)) }
    }
    @Volatile private var lastPathKind: PathKind? = null
    @Volatile private var firstFrameDecoded = false
    @Volatile private var initialSettled = false
    @Volatile private var mediaOnDirect: Boolean? = null
    @Volatile private var directConnectedAtMs = 0L
    @Volatile private var directMediaSinceMs = 0L
    @Volatile private var firstFrameAtMs = 0L
    @Volatile private var helloAtMs = 0L
    @Volatile private var displayChangedAtMs = 0L
    @Volatile private var expectedCodec: Codec? = null
    private val warmupFrames = AtomicInteger(0)
    private var settleJob: Job? = null
    val cursor = MutableStateFlow(CursorState())
    val audioOn = MutableStateFlow(if (monitorMode) false else app.settings.value.audio)
    val muteHostAudioOn = MutableStateFlow(app.settings.value.muteHostAudio)
    val avSyncOn = MutableStateFlow(app.settings.value.avSync)

    /** 锁定鼠标：鼠标一直只发移动了多少、不发位置（被控端隐藏光标时会自动这样，这是手动打开的） */
    val mouseLock = MutableStateFlow(false)

    /** 控制 Mac 时互换外接键盘的 Ctrl 和 ⌘（见 KeyboardController）：按设备记住，默认关闭 */
    val swapCtrlCommand = MutableStateFlow(saved?.swapCtrlCommand == true)

    fun setSwapCtrlCommand(on: Boolean) {
        swapCtrlCommand.value = on
        app.devices.setSwapCtrlCommand(code, on)
    }

    /** 本机播放声音出错 */
    val audioError = MutableStateFlow<String?>(null)

    /**
     * 对方的防窥模式（Hello 之后对方会说，之后有变化再说）。对方不支持（Linux、手机、旧版本）、还没说、
     * 重连的间隙里为 null：不显示这个开关。整台被控端一个状态，别的控制端打开 / 关掉了这里也跟着变
     */
    val privacyState = MutableStateFlow<PrivacyState?>(null)

    /** 没能打开防窥的原因（英文技术信息，对方给的） */
    val privacyDetail = MutableStateFlow<String?>(null)

    /** Windows 或 Mac 被控端当前是否处于系统锁屏状态。 */
    val hostLocked = MutableStateFlow(false)

    /** 正在执行一次远程解锁注入（防止连点重复输入） */
    val unlockBusy = MutableStateFlow(false)

    @Volatile
    private var autoUnlockChecked = false
    private var lockStateReceived = false
    private var unlockBusyJob: Job? = null

    /** 要防窥模式（开关）：首次连接按「自动开启防窥模式」设置初始化，重连时在连接选项里带上，对方就一直保持着 */
    @Volatile
    private var privacyWanted = !viewOnly && !monitorMode && app.settings.value.autoPrivacy

    /** 对方的扩展虚拟显示器（无线副屏）状态；对方不支持（手机、旧版本）、重连间隙为 null */
    val extendState = MutableStateFlow<ExtendState?>(null)

    /** 扩展虚拟显示器激活后对应的显示器名 */
    val extendDisplay = MutableStateFlow<String?>(null)

    /** 扩展虚拟显示器失败原因（英文技术信息） */
    val extendDetail = MutableStateFlow<String?>(null)

    /** 本会话选择的扩展副屏规格 */
    val extendSpec = MutableStateFlow(initialExtend ?: VirtualDisplaySpec(1920, 1200))
    val extraMarginPercent = MutableStateFlow(0)
    val followScreen = MutableStateFlow(true)
    val rotateExtend = MutableStateFlow(true)
    private var oppositeOrientation = false
    val windowPixels = MutableStateFlow<Pair<Int, Int>?>(null)
    private var resizeExtendJob: Job? = null

    /** 本会话是否已按屏幕尺寸初始化过一次默认扩展副屏规格（避免每次重开菜单覆盖用户的选择） */
    private var extendSpecSeeded = initialExtend != null

    /** 期望的扩展副屏规格：重连时在连接选项里带上，断线重连后保持副屏 */
    @Volatile
    private var extendWanted: VirtualDisplaySpec? = initialExtend

    /** 自适应分辨率（请求 Windows 主机切换虚拟显示器以匹配本机全屏比例，断开后主机自动恢复） */
    val adaptiveResolution = MutableStateFlow(!viewOnly && !monitorMode && app.settings.value.adaptiveResolution)

    val quality = MutableStateFlow(
        run {
            val codec = initialCodec(app.settings.value.codec, VideoDecoder.decodable)
            if (monitorMode) {
                Preset.NATIVE.monitorQuality(codec, initialExtend?.hz ?: 60, hdr = app.settings.value.hdr)
            } else {
                Preset.of(app.settings.value.preset).quality(codec, hdr = app.settings.value.hdr)
            }
        },
    )
    /** 当前解码画面是否处于 10-bit HDR10 模式（供 SessionActivity 切换 Window COLOR_MODE_HDR） */
    val hdrActive = MutableStateFlow(false)

    private val _clipboard = MutableSharedFlow<String>(extraBufferCapacity = 4)

    /** 被控端复制了文本（已经写进本机剪贴板），界面提示一下 */
    val clipboardIn: SharedFlow<String> = _clipboard.asSharedFlow()

    private val _textInputFocus = MutableSharedFlow<Boolean>(extraBufferCapacity = 4)

    /** 被控端点击了可编辑输入框 / 离开了输入框（供手机/平板端自动弹出或收起软键盘） */
    val textInputFocus: SharedFlow<Boolean> = _textInputFocus.asSharedFlow()

    private val _fsEvents = MutableSharedFlow<Pair<Int, JSONObject>>(extraBufferCapacity = 64)
    val fsEvents: SharedFlow<Pair<Int, JSONObject>> = _fsEvents.asSharedFlow()

    private val _termEvents = MutableSharedFlow<JSONObject>(extraBufferCapacity = 128)
    val termEvents: SharedFlow<JSONObject> = _termEvents.asSharedFlow()

    /** 对方的平台：连上之后以对方报告的为准，之前按系统名称猜 */
    val os: OsKind get() = hello.value?.platform?.takeIf { it != OsKind.UNKNOWN } ?: OsKind.of(hostOs.value)

    @Volatile
    private var resume: String? = resume

    @Volatile
    private var reconnectCode: String? = null

    /** 对方的端到端加密公钥：连上时确认过的（之后重连只认它） */
    @Volatile
    var hostKey: String? = hostKey
        private set

    /** 配对码：连上之后就不要了 */
    @Volatile
    private var pairing: String? = pairing

    /** 安全码（连上之后才有）：对方屏幕上显示的是同一个，不一样就是中间有人 */
    val safety = MutableStateFlow<String?>(null)

    @Volatile
    private var handle = 0L

    @Volatile
    private var sid = -1

    @Volatile
    private var closed = false

    @Volatile
    private var background = false
    private var connectedOnce = false

    /** 最近一次通过剪贴板自动同步接收或发出的文本（抑制双向回声循环，并避免切回前台重复推送旧文本） */
    @Volatile
    private var lastSyncedClipText: String? = null
    private var clipListener: android.content.ClipboardManager.OnPrimaryClipChangedListener? = null

    /** 被控端按槽位缓存的光标形状（动画光标反复用到的那几帧只传一次，见 [Media]）。只在一个会话里有效，只在会话线程上用 */
    private val cursorSlots = HashMap<Int, CursorState>()
    private val wake = Object()
    private var woken = false

    private val sync = AvSync()
    private val decoder = VideoDecoder(
        sync,
        requestKeyframe = { command { Commands.keyframe(it) } },
        onTooLarge = { c, w, h -> onTooLarge(c, w, h) },
        onStats = { decoderStats.value = it },
        onHdrChanged = { hdrActive.value = it },
        onFrameReady = ::onFrameReady,
        onDecodedFrame = ::onDecodedFrame,
    )

    /** 收到过本机解码器放不下的画面：按画面尺寸算出的短边上限（只对那种格式有效；对方换了屏幕 / 转了屏就作废） */
    @Volatile
    private var frameLimit: Pair<Codec, Int>? = null

    /** 双指放大着：整个画面显示多大（本机像素），按它向对方要更清楚的画面（见 [setZoom]）；没放大时为 null */
    @Volatile
    private var zoomShown: Pair<Float, Float>? = null

    @Volatile
    private var manualResolution = false

    /** 最近一次 [setZoom] 要的（等手指停下来才生效），只在主线程上用 */
    private var zoomWanted: Pair<Float, Float>? = null
    private var zoomJob: Job? = null

    /** 最近上报的显示参数（宽度/高度/DPI/刷新率），用于握手预协商及运行中防抖重协商 */
    @Volatile
    private var lastDisplayPref: IntArray? = null
    private var displayPrefJob: Job? = null

    /** 最近发给对方的画质设置 */
    @Volatile
    private var sentSettings: Quality? = null

    @Volatile private var audio: AudioPlayer? = null
    private var audioToken = 0L
    private val sender = InputSender(
        deliver = { events ->
            if (!viewOnly) {
                command { Commands.input(it, events) }
            } else if (events.length() == 1 && events.optJSONObject(0)?.optString("type") == "releaseAll") {
                command { Commands.input(it, events) }
            }
        },
        deliverKey = { code, down ->
            if (!viewOnly) {
                val h = handle
                val s = sid
                if (h != 0L && s >= 0 && !closed) Native.ctlKey(h, s, code, down)
            }
        },
        deliverMouseMove = { x, y ->
            if (!viewOnly) {
                val h = handle
                val s = sid
                if (h != 0L && s >= 0 && !closed) Native.ctlSendMouseMove(h, s, x, y)
            }
        },
        deliverMouseDelta = { dx, dy ->
            if (!viewOnly) {
                val h = handle
                val s = sid
                if (h != 0L && s >= 0 && !closed) Native.ctlSendMouseDelta(h, s, dx, dy)
            }
        },
        deliverMouseButton = { button, down ->
            if (!viewOnly) {
                val h = handle
                val s = sid
                if (h != 0L && s >= 0 && !closed) Native.ctlSendMouseButton(h, s, button, down)
            }
        },
        deliverWheel = { dx, dy ->
            if (!viewOnly) {
                val h = handle
                val s = sid
                if (h != 0L && s >= 0 && !closed) Native.ctlSendWheel(h, s, dx, dy)
            }
        },
    )

    fun start() {
        // 等的被控端上线了 / 与服务器重新连上了：叫醒等待中的连接线程
        scope.launch {
            client.hostOnline.collect { if (it == (reconnectCode ?: code)) signal() }
        }
        if (!transferOnly) {
            scope.launch {
                var lastText = app.settings.value.enableClipboardSync
                var lastFiles = app.settings.value.enableClipboardFileSync
                if (lastText) {
                    // 记录会话启动前本机已有剪贴板，避免刚连上就把旧剪贴板覆盖到电脑上；仅同步会话期间的新复制内容
                    lastSyncedClipText = app.clipboard.read()
                }
                app.settings.flow.collect { s ->
                    if (s.enableClipboardSync != lastText || s.enableClipboardFileSync != lastFiles) {
                        if (!lastText && s.enableClipboardSync) {
                            lastSyncedClipText = app.clipboard.read()
                        }
                        lastText = s.enableClipboardSync
                        lastFiles = s.enableClipboardFileSync
                        syncClipboardPolicy(text = lastText, files = lastFiles)
                    }
                }
            }
            if (!viewOnly && !monitorMode) {
                clipListener = app.clipboard.observeChanges {
                    maybePushLocalClipboard()
                }
            }
        }
        scope.launch {
            client.server.collect { signal() }
        }
        thread(name = "airhand-session") {
            runCatching { android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_DISPLAY) }
            run()
        }
    }

    // ───────────────────────────── 连接 ─────────────────────────────

    private fun signal() = synchronized(wake) {
        woken = true
        wake.notifyAll()
    }

    /** 最多等 `ms`，被 [signal] 叫醒时提前返回 */
    private fun sleep(ms: Long) = synchronized(wake) {
        if (!woken && !closed) wake.wait(ms)
        woken = false
    }

    private fun run() {
        client.acquire()
        try {
            var attempts = 0
            while (!closed) {
                connectStartedAt = SystemClock.elapsedRealtime()
                val directTarget = directAddr.takeIf { reconnectCode == null }
                // The shared controller can authenticate a paired LAN peer while the
                // broker is still connecting. Only the native controller must exist.
                val tryLocal = !hostKey.isNullOrBlank()
                val serverProblem = if (directTarget != null || tryLocal) {
                    var waited = 0L
                    while (!closed && client.handle() == 0L && waited < FIRST_SERVER_WAIT_MS) {
                        sleep(50)
                        waited += 50
                    }
                    if (!closed && client.handle() == 0L) Problem("notConnected") else null
                } else {
                    waitServer(if (connectedOnce) Long.MAX_VALUE else FIRST_SERVER_WAIT_MS)
                }
                if (closed) break
                if (serverProblem != null) {
                    _phase.value = Phase.Failed(serverProblem)
                    break
                }
                val h = client.handle()
                val settings = currentSettings()
                sentSettings = settings
                _connectStage.value = ConnectStage.CONNECTING
                // 按协商的画质与本机显示参数建编码器/虚拟屏，避免声音采集与首帧争用资源，并让第 1 帧直接按最终分辨率出帧。
                // 防窥模式也在握手里就说：断线重连时对方一直保持着，它的屏幕不会在重连的间隙露出来
                val clipSyncWanted = !viewOnly && !monitorMode && !transferOnly && app.settings.value.enableClipboardSync
                val cmd = if (directTarget != null) {
                    Commands.connectDirect(
                        directTarget,
                        resume,
                        settings,
                        hostKey,
                        pairing,
                        if (transferOnly) false else clipSyncWanted,
                        if (transferOnly) false else privacyWanted,
                        if (monitorMode || transferOnly) null else currentDisplayPrefJson(),
                        !viewOnly && !transferOnly && muteHostAudioOn.value,
                        if (transferOnly) null else extendWanted,
                        transferOnly = transferOnly,
                    )
                } else {
                    Commands.connect(
                        reconnectCode ?: code,
                        resume,
                        settings,
                        hostKey,
                        pairing,
                        if (transferOnly) false else clipSyncWanted,
                        if (transferOnly) false else privacyWanted,
                        if (monitorMode || transferOnly) null else currentDisplayPrefJson(),
                        !viewOnly && !transferOnly && muteHostAudioOn.value,
                        if (transferOnly) null else extendWanted,
                        transferOnly = transferOnly,
                    )
                }
                val r = runCatching { JSONObject(Native.ctlCall(h, cmd.toString())) }
                    .getOrElse { JSONObject().put("err", JSONObject().put("kind", "failed").put("detail", it.toString())) }
                if (closed) {
                    r.optJSONObject("ok")?.let { Native.ctlCall(h, Commands.disconnect(it.getInt("sid")).toString()) }
                    break
                }
                val ok = r.optJSONObject("ok")
                if (ok != null) {
                    attempts = 0
                    onConnected(h, ok)
                    val end = pump(h, ok.getInt("sid")) ?: break
                    sid = -1
                    resetWarmupState()
                    resetPrivacy()
                    resetUnlockState()
                    decoder.resetStream()
                    hdrActive.value = false
                    stats.value = null
                    directDiag.value = null
                    stopAudio()
                    if (closed) break
                    if (!end.second) {
                        // 对方拒绝 / 没回应 / 断开了我们：第一次就没进去的话回到首页说明原因
                        _phase.value = if (connectedOnce) Phase.Ended(end.first) else Phase.Failed(end.first)
                        break
                    }
                    val handoff = end.first.kind == "hostUnresponsive" ||
                        SystemClock.elapsedRealtime() - lastNetworkChangeMs < 5_000L
                    if (connectedOnce && directTarget != null && handoff) {
                        // 只使用本账号下与握手公钥一致的已保存设备，按控制码重新发现公网直连。
                        val known = app.devices.findByHostKey(hostKey)
                        reconnectCode = known?.code?.let(Code::parse)
                        if (reconnectCode != null) resume = known?.resume
                    }
                    _phase.value = Phase.Reconnecting(end.first)
                    if (!handoff) sleep(RETRY_MS)
                    continue
                }
                val p = Problem.parse(r.optJSONObject("err"))
                attempts++
                when (p.kind) {
                    // 带着凭证（我的设备里保存的、或者断线重连）而对方不在线：等它。凭证作废了的话服务器回答的是
                    // kicked（见下面），所以不用再拿控制码试一次——那样会算一次猜错，占掉这个 IP 的额度
                    "hostOffline" -> {
                        _phase.value = Phase.WaitingHost(p)
                        // 对方上线时服务器通知（signal）；保险起见隔一会儿也再问一次
                        sleep(OFFLINE_RECHECK_MS)
                    }
                    // 重连凭证作废了（对方断开过所有控制端，或者换了控制码）：还没连上过（从我的设备打开）就丢掉凭证、
                    // 用控制码直接连；连上过就不再自动重连
                    "kicked" -> {
                        val retryPlain = resume != null && !connectedOnce
                        resume = null
                        if (retryPlain) continue
                        _phase.value = if (connectedOnce) Phase.Ended(p) else Phase.Failed(p)
                        break
                    }
                    "notConnected", "serverTimeout", "serverLost" -> {
                        if (!connectedOnce && attempts >= 3) {
                            _phase.value = Phase.Failed(p)
                            break
                        }
                        if (connectedOnce) _phase.value = Phase.Reconnecting(p)
                        sleep(RETRY_MS * 2)
                    }
                    else -> {
                        _phase.value = if (connectedOnce) Phase.Ended(p) else Phase.Failed(p)
                        break
                    }
                }
            }
        } catch (e: Exception) {
            Log.e(TAG, "session thread failed", e)
            _phase.value = Phase.Failed(Problem("failed", e.toString()))
        } finally {
            stopAudio()
            client.release()
            if (closed) _phase.value = Phase.Closed
        }
    }

    /** 等到连上服务器。返回 null 表示连上了；第一次连接时等不到就返回原因 */
    private fun waitServer(limitMs: Long): Problem? {
        val start = SystemClock.elapsedRealtime()
        while (!closed) {
            val remaining = limitMs - (SystemClock.elapsedRealtime() - start)
            when (val s = client.server.value) {
                is ServerState.Connected -> if (client.handle() != 0L) return null
                is ServerState.Disconnected -> {
                    // 版本不一致、证书不对、设置写错了：等下去也不会好
                    if (!connectedOnce && s.reason.kind in listOf("incompatible", "certMismatch", "failed")) return s.reason
                    if (remaining <= 0) return s.reason
                }
                else -> if (remaining <= 0) return Problem("serverTimeout")
            }
            if (remaining <= 0) return Problem("serverTimeout")
            sleep(remaining)
        }
        return null
    }

    /** 服务器给出的对方名称和系统，开始会话时记进"我的设备" */
    private var grantName = ""
    private var grantOs = ""
    @Volatile private var connectStartedAt = 0L

    /** 连上了被控端（还没开始：对方可能要先问它的用户，见 [onHello]） */
    private fun onConnected(h: Long, ok: JSONObject) {
        handle = h
        sid = ok.getInt("sid")
        resetWarmupState()
        // 光标的槽位是被控端为一个会话分配的：新的会话从头开始
        cursorSlots.clear()
        // 防窥模式：对方在 Hello 之后重新说（要不要开着已经在握手里告诉它了）
        resetPrivacy()
        resetUnlockState()
        resume = Resume.fromJson(ok.optJSONArray("resume")) ?: resume
        // 端到端握手确认过的对方公钥：之后重连只认它；配对码用过了
        ok.optString("hostKey").takeIf { it.isNotBlank() }?.let { hostKey = it }
        safety.value = ok.optString("safety").takeIf { it.isNotBlank() }
        pairing = null
        grantName = ok.optString("hostName")
        grantOs = ok.optString("hostOs")
        if (grantName.isNotBlank() && saved?.alias.isNullOrBlank()) hostName.value = grantName
        hostOs.value = grantOs
        _connectStage.value = ConnectStage.NEGOTIATING
        if (background) applyBackground()
        Log.i(TAG, "connected to $code ($grantName, $grantOs)")
    }

    /** 会话开始（对方同意了，或者不需要同意） */
    private fun onHello() {
        if (!transferOnly && (directAddr == null || !hostKey.isNullOrBlank())) {
            // A direct session returns an empty token. Keep any real code-based token.
            val byCode = directAddr == null || reconnectCode != null
            app.devices.connected(reconnectCode ?: code, grantName, grantOs, if (byCode) resume.orEmpty() else "", hostKey)
        }
        connectedOnce = true
        if (transferOnly) {
            _phase.value = Phase.Live
            return
        }
        if (!firstFrameDecoded) {
            _connectStage.value = if (privacyWanted || privacyState.value == PrivacyState.STARTING) {
                ConnectStage.PREPARING_DISPLAY
            } else {
                ConnectStage.WAITING_FIRST_FRAME
            }
        }
        _phase.value = Phase.Live
        // Layout or rotation can arrive after the handshake but before Hello.
        scope.launch {
            if (adaptiveResolution.value && !viewOnly) sendDisplayPreference()
            scheduleExtendResize()
        }
        // The initial lockState follows Hello, or may already have arrived.
        if (lockStateReceived) maybeAutoUnlock()
        if (firstFrameDecoded) scheduleAudio()
        checkSettleReady()
    }

    private fun onFrameReady(ready: Boolean) {
        if (!ready) {
            synchronized(settleLock) {
                firstFrameDecoded = false
                _frameReady.value = false
            }
            return
        }
        val settled = synchronized(settleLock) {
            if (sid < 0 || closed) {
                _frameReady.value = false
                return
            }
            firstFrameDecoded = true
            if (firstFrameAtMs == 0L) firstFrameAtMs = SystemClock.elapsedRealtime()
            if (initialSettled) {
                _frameReady.value = true
                true
            } else {
                _connectStage.value = ConnectStage.OPTIMIZING_STREAM
                false
            }
        }
        // 在黑幕遮罩后提前拉起音频与 AvSync 预热，避免揭幕瞬间音画重启卡顿
        scheduleAudio()
        if (!settled) {
            ensureSettleLoop()
            checkSettleReady()
        }
    }

    private fun resetWarmupState() {
        synchronized(settleLock) {
            firstFrameDecoded = false
            initialSettled = false
            mediaOnDirect = null
            directConnectedAtMs = 0L
            directMediaSinceMs = 0L
            firstFrameAtMs = 0L
            helloAtMs = 0L
            displayChangedAtMs = 0L
            expectedCodec = null
            warmupFrames.set(0)
            settleJob?.cancel()
            settleJob = null
            _frameReady.value = false
        }
    }

    private fun onDecodedFrame() {
        if (initialSettled || !firstFrameDecoded) return
        val count = warmupFrames.incrementAndGet()
        if (count >= DIRECT_WARMUP_FRAMES) checkSettleReady()
    }

    private fun onMediaPath(direct: Boolean) {
        synchronized(settleLock) {
            val prev = mediaOnDirect
            mediaOnDirect = direct
            if (direct && prev != true) {
                directMediaSinceMs = SystemClock.elapsedRealtime()
                warmupFrames.set(0)
            }
        }
        if (!initialSettled) checkSettleReady()
    }

    private fun ensureSettleLoop() {
        synchronized(settleLock) {
            if (initialSettled || closed || settleJob?.isActive == true) return
            settleJob = scope.launch {
                while (!closed && !initialSettled) {
                    delay(SETTLE_POLL_MS)
                    checkSettleReady()
                }
            }
        }
    }

    private fun checkSettleReady() {
        val revealedMs: Long?
        val onDirect: Boolean?
        val frames: Int
        synchronized(settleLock) {
            if (initialSettled) return
            val nowMs = SystemClock.elapsedRealtime()
            if (!evaluateSettleReadyLocked(nowMs)) return
            initialSettled = true
            settleJob?.cancel()
            settleJob = null
            _frameReady.value = true
            revealedMs = if (connectStartedAt > 0L) nowMs - connectStartedAt else null
            onDirect = mediaOnDirect
            frames = warmupFrames.get()
        }
        Log.i(TAG, "stream settled & revealed after ${revealedMs ?: -1} ms (direct=$onDirect, warmupFrames=$frames)")
    }

    private fun evaluateSettleReadyLocked(nowMs: Long): Boolean {
        if (!firstFrameDecoded || sid < 0 || closed || _phase.value != Phase.Live) return false
        val stage = directDiag.value?.stage
        val p2pHandoffImminent = mediaOnDirect != true && (stage == "disco" || stage == "connected")
        val hardCapMs = if (p2pHandoffImminent) MAX_SETTLE_WITH_HANDOFF_MS else MAX_SETTLE_AFTER_FIRST_FRAME_MS
        if (firstFrameAtMs > 0L && nowMs - firstFrameAtMs >= hardCapMs) return true
        if (expectedCodec != null && encoder.value?.codec != expectedCodec && helloAtMs > 0L && nowMs - helloAtMs < CODEC_SETTLE_MAX_MS) {
            return false
        }
        if (displayChangedAtMs > 0L && nowMs - displayChangedAtMs < DISPLAY_SETTLE_MS) {
            return false
        }
        val sinceFirst = if (firstFrameAtMs > 0L) nowMs - firstFrameAtMs else 0L
        val sinceHello = if (helloAtMs > 0L) nowMs - helloAtMs else sinceFirst
        if (mediaOnDirect == true) {
            val sinceDirect = if (directMediaSinceMs > 0L) nowMs - directMediaSinceMs else sinceFirst
            val directReady = warmupFrames.get() >= DIRECT_WARMUP_FRAMES || sinceDirect >= DIRECT_WARMUP_MS
            val audioReady = !audioOn.value || sinceFirst >= MIN_AUDIO_WARMUP_MS
            return directReady && audioReady
        }
        return when (stage) {
            "failed" -> sinceFirst >= RELAY_WARMUP_MS
            "connected" -> {
                val sinceConn = if (directConnectedAtMs > 0L) nowMs - directConnectedAtMs else 0L
                if (sinceConn < DIRECT_CONNECTED_STATIC_GRACE_MS && sinceHello < DIRECT_CONNECTED_WAIT_MS) {
                    false
                } else {
                    sinceFirst >= RELAY_WARMUP_MS
                }
            }
            "disco" -> {
                if (sinceHello < DIRECT_HANDOFF_WAIT_MS) {
                    false
                } else {
                    sinceFirst >= RELAY_WARMUP_MS
                }
            }
            else -> {
                if (sinceHello < DIRECT_PROBING_WAIT_MS) {
                    false
                } else {
                    sinceFirst >= RELAY_WARMUP_MS
                }
            }
        }
    }

    private fun scheduleAudio() {
        val currentSid = sid
        scope.launch(Dispatchers.IO) { startAudio(currentSid) }
    }

    /** 读会话数据直到会话结束。返回 (原因, 是否重连)；用户关闭时返回 null */
    private fun pump(h: Long, sid: Int): Pair<Problem, Boolean>? {
        var quickNulls = 0
        while (!closed) {
            if (client.handle() != h) return Problem("serverLost", "connection restarted") to true
            val t0 = SystemClock.elapsedRealtime()
            val dbuf = videoBufPool.poll()
            val b: ByteArray? = if (dbuf != null) {
                val n = Native.ctlPollSessionBuf(h, sid, dbuf, 250)
                when {
                    n == 0 || n == -1 -> {
                        videoBufPool.offer(dbuf)
                        if (SystemClock.elapsedRealtime() - t0 < 50 && ++quickNulls > 20) return Problem("sessionEnded") to true
                        continue
                    }
                    n < -1 -> {
                        videoBufPool.offer(dbuf)
                        Native.ctlPollSession(h, sid, 0)
                    }
                    else -> {
                        quickNulls = 0
                        if (dbuf.get(0) == '{'.code.toByte()) {
                            val arr = ByteArray(n)
                            val dup = dbuf.duplicate()
                            dup.limit(n)
                            dup.position(0)
                            dup.get(arr)
                            videoBufPool.offer(dbuf)
                            arr
                        } else if (Media.kind(dbuf, n) == Media.VIDEO) {
                            handleDirectVideo(h, sid, dbuf, n)
                            continue
                        } else {
                            val arr = ByteArray(n)
                            val dup = dbuf.duplicate()
                            dup.limit(n)
                            dup.position(0)
                            dup.get(arr)
                            videoBufPool.offer(dbuf)
                            arr
                        }
                    }
                }
            } else {
                Native.ctlPollSession(h, sid, 250)
            }
            if (b == null) {
                // 队列不在了（不应该发生）：别空转
                if (SystemClock.elapsedRealtime() - t0 < 50 && ++quickNulls > 20) return Problem("sessionEnded") to true
                continue
            }
            quickNulls = 0
            if (b.isEmpty()) continue
            if (b[0] == '{'.code.toByte()) {
                val e = runCatching { JSONObject(String(b, Charsets.UTF_8)) }.getOrNull() ?: continue
                if (e.optString("type") == "closed") {
                    Native.ctlCall(h, Commands.disconnect(sid).toString())
                    return Problem.parse(e.optJSONObject("reason")) to e.optBoolean("retry", true)
                }
                handleEvent(e)
            } else {
                handlePacket(h, sid, b)
            }
        }
        return null
    }

    private fun handleDirectVideo(h: Long, sid: Int, dbuf: ByteBuffer, len: Int) {
        val v = Media.video(dbuf, len) ?: run {
            val seq = Media.seq(dbuf)
            videoBufPool.offer(dbuf)
            Native.ctlAck(h, sid, seq)
            return
        }
        if (videoSize.value != v.width to v.height) videoSize.value = v.width to v.height
        val off = Media.payload(dbuf, len)
        decoder.submit(
            VideoPacket(
                seq = v.seq,
                key = v.key,
                codec = v.codec,
                width = v.width,
                height = v.height,
                ptsUs = v.captureUs,
                offset = off,
                length = len - off,
                ack = { Native.ctlAck(h, sid, v.seq) },
                colorHdr = v.colorHdr,
                directBuf = dbuf,
                recycleCb = { videoBufPool.offer(dbuf) },
            ),
        )
    }

    /** 媒体包（格式见 [Media]） */
    private fun handlePacket(h: Long, sid: Int, b: ByteArray) {
        when (Media.kind(b)) {
            Media.VIDEO -> {
                val v = Media.video(b) ?: run {
                    // 不认识的编码格式：丢掉，但照样确认（否则对方的在途帧满了就不再发画面）
                    Native.ctlAck(h, sid, Media.seq(b))
                    return
                }
                if (videoSize.value != v.width to v.height) videoSize.value = v.width to v.height
                decoder.submit(
                    VideoPacket(
                        seq = v.seq,
                        key = v.key,
                        codec = v.codec,
                        width = v.width,
                        height = v.height,
                        ptsUs = v.captureUs,
                        data = b,
                        // 负载从头里写的长度处开始（以后的版本可能把头加长）
                        offset = Media.payload(b),
                        length = b.size - Media.payload(b),
                        ack = { Native.ctlAck(h, sid, v.seq) },
                        colorHdr = v.colorHdr,
                    ),
                )
            }
            Media.CURSOR -> {
                val c = Media.cursor(b)
                val s = c.shape
                // 新的形状存进槽位；只带槽位的（例如动画光标的下一帧）用槽位里已有的，万一没有就保持原样
                val shape = when {
                    s != null -> cursorBitmap(b, s.width, s.height)
                        ?.let { CursorState(c.visible, it, s.hotX, s.hotY) }
                        ?.also { cursorSlots[c.slot] = it }
                    c.cached -> cursorSlots[c.slot]
                    else -> null
                }
                cursor.value = (shape ?: cursor.value).copy(visible = c.visible, inFrame = c.inFrame)
            }
            Media.AUDIO -> {
                val a = Media.audio(b)
                val o = Media.payload(b)
                audio?.submit(AudioPacket(a.start, a.captureUs, b, o, b.size - o, System.nanoTime()))
            }
        }
    }

    private fun handleEvent(e: JSONObject) {
        when (e.optString("type")) {
            "hello" -> {
                val codecs = e.optJSONArray("codecs").strings().mapNotNull { Codec.fromWire(it) }
                val h = HostHello(
                    hostname = e.optString("hostname"),
                    os = e.optString("os"),
                    version = e.optString("version"),
                    displays = DisplayInfo.parseList(e.optJSONArray("displays")),
                    current = e.optInt("current"),
                    codecs = codecs,
                    platform = OsKind.fromWire(e.optString("platform")),
                    touch = e.optBoolean("touch"),
                    actions = e.optJSONArray("actions").strings().mapNotNull { SystemAction.fromWire(it) },
                    supportsPower = if (e.has("supportsPower")) e.optBoolean("supportsPower")
                        else OsKind.fromWire(e.optString("platform")) == OsKind.WINDOWS,
                    supportsPreview = e.optBoolean("supportsPreview", false),
                )
                hello.value = h
                displays.value = h.displays
                currentDisplay.value = h.current
                if (videoSize.value == null) {
                    h.displays.firstOrNull { it.index == h.current }
                        ?.takeIf { it.width > 0 && it.height > 0 }
                        ?.let { videoSize.value = it.width to it.height }
                }
                if (h.hostname.isNotBlank() && saved?.alias.isNullOrBlank()) hostName.value = h.hostname
                if (transferOnly) {
                    onHello()
                    return
                }
                // macOS 虚拟显示器固定 60 Hz：修正初始扩展规格与目标帧率，避免显示/请求不可达的高刷
                if (h.platform == OsKind.MAC) {
                    if (extendSpec.value.hz > 60) extendSpec.value = extendSpec.value.copy(hz = 60)
                    extendWanted?.takeIf { it.hz > 60 }?.let { extendWanted = it.copy(hz = 60) }
                }
                // 用户选的格式；自动时选双方都支持的压缩率最高的格式（对方能编码、本机能硬件解码）
                val best = pickCodec(codecs)
                val curQ = quality.value
                val targetFps = if (h.platform == OsKind.MAC && monitorMode) minOf(curQ.fps, 60) else curQ.fps
                synchronized(settleLock) {
                    helloAtMs = SystemClock.elapsedRealtime()
                    if (curQ.codec != best) {
                        expectedCodec = best
                    }
                }
                if (curQ.codec != best || curQ.fps != targetFps) {
                    val nextQ = if (monitorMode && curQ.fps != targetFps) {
                        Preset.matchMonitor(curQ)?.monitorQuality(best, targetFps, curQ.hdr)
                            ?: curQ.copy(codec = best, fps = targetFps)
                    } else {
                        curQ.copy(codec = best)
                    }
                    setQuality(nextQ)
                } else {
                    refreshSettings()
                }
                syncClipboardPolicy()
                onHello()
            }
            "encoder" -> {
                val enc = EncoderInfo(
                    Codec.fromWire(e.optString("codec")) ?: Codec.H264,
                    e.optString("name"),
                    e.optBoolean("hardware"),
                    e.optInt("width"),
                    e.optInt("height"),
                )
                encoder.value = enc
                synchronized(settleLock) {
                    if (expectedCodec == enc.codec) {
                        expectedCodec = null
                    }
                    if (displayChangedAtMs != 0L) {
                        displayChangedAtMs = 0L
                    }
                }
                checkSettleReady()
            }
            "displays" -> {
                val prev = currentDisplay.value
                displays.value = DisplayInfo.parseList(e.optJSONArray("displays"))
                currentDisplay.value = e.optInt("current")
                if (monitorMode && currentDisplay.value != prev) {
                    decoder.resetStream()
                }
                if (!initialSettled && adaptiveResolution.value && firstFrameDecoded) {
                    synchronized(settleLock) {
                        displayChangedAtMs = SystemClock.elapsedRealtime()
                    }
                }
                // 转了屏 / 换了屏幕：按新的尺寸重新算解码器放不放得下
                frameLimit = null
                refreshSettings()
            }
            "path" -> {
                val direct = e.optBoolean("direct")
                lastPathKind = PathKind.fromWire(e.optString("pathKind"))
                    ?: if (direct) lastPathKind else PathKind.RELAY
                if (direct) directRetrying.value = false
                onMediaPath(direct)
            }
            "stats" -> {
                fun parseMetric(o: JSONObject?): StageMetric? = o?.let {
                    StageMetric(it.optDouble("p50").toFloat(), it.optDouble("p95").toFloat())
                }
                val stagesObj = e.optJSONObject("stages")
                val stages = stagesObj?.let { s ->
                    val cap = parseMetric(s.optJSONObject("captureMs"))
                    val enc = parseMetric(s.optJSONObject("encodeMs"))
                    val snd = parseMetric(s.optJSONObject("sendMs"))
                    val net = parseMetric(s.optJSONObject("netMs"))
                    if (cap != null && enc != null && snd != null) {
                        PipelineStages(cap, enc, snd, net)
                    } else null
                }
                val isDirect = e.optBoolean("direct")
                val pk = PathKind.fromWire(e.optString("pathKind"))
                    ?: if (isDirect) lastPathKind ?: PathKind.P2P else PathKind.RELAY
                lastPathKind = pk
                stats.value = Stats(
                    fps = e.optDouble("fps").toFloat(),
                    kbps = e.optDouble("kbps").toFloat(),
                    rttMs = if (e.isNull("rttMs")) null else e.optDouble("rttMs").toFloat(),
                    width = e.optInt("width"),
                    height = e.optInt("height"),
                    direct = isDirect,
                    jitterMs = if (e.isNull("jitterMs")) null else e.optDouble("jitterMs").toFloat(),
                    stallPct = e.optDouble("stallPct").toFloat(),
                    fecRecovered = e.optLong("fecRecovered", 0L),
                    rawLossPct = e.optDouble("rawLossPct", 0.0).toFloat(),
                    stages = stages,
                    targetKbps = if (e.has("targetKbps") && !e.isNull("targetKbps")) e.optInt("targetKbps") else null,
                    encoderKbps = if (e.has("encoderKbps") && !e.isNull("encoderKbps")) e.optInt("encoderKbps") else null,
                    targetFps = if (e.has("targetFps") && !e.isNull("targetFps")) e.optInt("targetFps") else null,
                    hostFps = if (e.has("hostFps") && !e.isNull("hostFps")) e.optDouble("hostFps").toFloat() else null,
                    dropCapture = e.optInt("dropCapture", 0),
                    dropNet = e.optInt("dropNet", 0),
                    nic = e.optStringOrNull("nic"),
                    hostNic = e.optStringOrNull("hostNic"),
                    pathKind = pk,
                )
                if (isDirect) directRetrying.value = false
                onMediaPath(isDirect)
            }
            "notice" -> {
                val o = e.optJSONObject("notice") ?: return
                val n = Notice(
                    o.optString("kind"), o.optStringOrNull("detail"), o.optBoolean("screen"), o.optBoolean("input"),
                    o.optBoolean("active"), o.optLong("retryAfterSecs", 0L),
                )
                val m = notices.value.toMutableMap()
                when (n.kind) {
                    "captureRecovered" -> m.remove("capture")
                    "audioRecovered" -> m.remove("audio")
                    "captureFailed" -> m["capture"] = n
                    "audioFailed" -> m["audio"] = n
                    "missingPermissions" -> if (!n.screen && !n.input) m.remove("permissions") else m["permissions"] = n
                    // 对方 Mac 走 Wi-Fi、AWDL 开着：插上网线、暂停了 AWDL 时撤下
                    "awdl" -> if (n.active) m["awdl"] = n else m.remove("awdl")
                    // 锁屏自动解锁结果/防爆破冷却：retryAfterSecs > 0 显示冷却并结束忙碌态；
                    // retryAfterSecs == 0 撤下冷却，且同样立即结束 unlockBusy（被控端主动回执解锁结束或失败）
                    "unlockCooldown" -> {
                        if (n.retryAfterSecs > 0L) {
                            m["unlockCooldown"] = n
                        } else {
                            m.remove("unlockCooldown")
                        }
                        unlockBusy.value = false
                        unlockBusyJob?.cancel()
                        unlockBusyJob = null
                    }
                    else -> m[n.kind] = n
                }
                notices.value = m
            }
            "clipboard" -> {
                if (viewOnly || monitorMode || (!transferOnly && !app.settings.value.enableClipboardSync)) return
                val text = e.optString("text")
                if (text.isNotEmpty()) {
                    lastSyncedClipText = text
                    val isUrl = TransferHistory.isPureUrl(text)
                    TransferHistory.record(
                        kind = TransferHistory.Kind.TEXT,
                        outgoing = false,
                        title = app.getString(if (isUrl) R.string.transfer_hist_url else R.string.transfer_hist_clipboard),
                        preview = text.replace('\n', ' ').take(120),
                        source = TransferHistory.Source.REMOTE,
                        fullText = text,
                    )
                    scope.launch {
                        if (viewOnly) return@launch
                        app.clipboard.write(text)
                        _clipboard.tryEmit(text)
                    }
                }
            }
            // 对方复制了文件：换一个 key，放进手机的剪贴板（别的应用读的时候才取），通知里可以保存到下载
            "clipboardFiles" -> {
                if (monitorMode) return
                val h = handle
                val s = sid
                val items = e.optJSONArray("items") ?: return
                val isDrop = e.optBoolean("isDrop", false)
                if (h == 0L || s < 0) return
                scope.launch(Dispatchers.IO) {
                    val cmd = JSONObject().put("cmd", "remoteFiles").put("sid", s).put("clip", e.optInt("clip"))
                    val r = runCatching { JSONObject(Native.ctlCall(h, cmd.toString())) }.getOrNull() ?: return@launch
                    if (r.has("ok")) ClipFiles.apply(app, r.getLong("ok"), items, isDrop = isDrop)
                }
            }
            "fileError" -> Log.w(TAG, "a clipboard file couldn't be transferred: ${e.optString("name")} (${e.optString("error")})")
            "privacy" -> {
                val s = PrivacyState.fromWire(e.optStringOrNull("state"))
                // 开关跟着对方说的变：别的控制端打开 / 关掉了、没能打开，都以对方的为准
                privacyWanted = s.active
                privacyDetail.value = e.optStringOrNull("detail")
                privacyState.value = s
                if (!firstFrameDecoded) {
                    _connectStage.value = if (s == PrivacyState.STARTING) {
                        ConnectStage.PREPARING_DISPLAY
                    } else {
                        ConnectStage.WAITING_FIRST_FRAME
                    }
                }
            }
            "extend" -> {
                val s = ExtendState.fromWire(e.optStringOrNull("state"))
                // 被动观察到的其他控制端扩展状态不写入 extendWanted；专用副屏模式保留 extendWanted 防止重连退化为普通远程控制
                if (!monitorMode && !s.active) extendWanted = null
                extendDisplay.value = e.optStringOrNull("display")
                extendDetail.value = e.optStringOrNull("detail")
                extendState.value = s
                if (s == ExtendState.ON) scope.launch { scheduleExtendResize() }
            }
            "lockState" -> {
                val locked = e.optBoolean("locked")
                lockStateReceived = true
                hostLocked.value = locked
                if (!locked) {
                    unlockBusy.value = false
                    unlockBusyJob?.cancel()
                }
                maybeAutoUnlock()
            }
            "textInputFocus" -> {
                _textInputFocus.tryEmit(e.optBoolean("active"))
            }
            "fs" -> {
                val reqId = e.optInt("reqId", -1)
                val resp = e.optJSONObject("resp")
                if (reqId >= 0 && resp != null) {
                    _fsEvents.tryEmit(reqId to resp)
                }
            }
            "term" -> {
                val ev = e.optJSONObject("event")
                if (ev != null) {
                    _termEvents.tryEmit(ev)
                }
            }
            "directDiag" -> {
                val diag = DirectDiag(
                    round = e.optInt("round"),
                    stage = e.optString("stage"),
                    oursV6 = e.optInt("oursV6"),
                    oursV4 = e.optInt("oursV4"),
                    theirsV6 = e.optInt("theirsV6"),
                    theirsV4 = e.optInt("theirsV4"),
                    hardNat = e.optBoolean("hardNat"),
                    relayMasked = e.optBoolean("relayMasked"),
                    discoRx = e.optInt("discoRx"),
                    birthday = e.optBoolean("birthday"),
                    peer = e.optStringOrNull("peer"),
                    detail = e.optStringOrNull("detail"),
                )
                directDiag.value = diag
                if (diag.stage == "connected") {
                    synchronized(settleLock) {
                        if (directConnectedAtMs == 0L) {
                            directConnectedAtMs = SystemClock.elapsedRealtime()
                        }
                    }
                }
                if (diag.stage == "connected" || diag.stage == "failed") {
                    directRetrying.value = false
                    checkSettleReady()
                }
            }
        }
    }

    /** 新的会话、会话断了：对方还没说它的防窥模式（不显示开关）。要不要开着（[privacyWanted]）留着，重连时告诉对方 */
    private fun resetPrivacy() {
        privacyState.value = null
        privacyDetail.value = null
        extendState.value = null
        extendDisplay.value = null
        extendDetail.value = null
    }

    private fun resetUnlockState() {
        hostLocked.value = false
        unlockBusy.value = false
        autoUnlockChecked = false
        lockStateReceived = false
        unlockBusyJob?.cancel()
        unlockBusyJob = null
    }

    /** 当前已确认的对方公钥（优先本会话握手确认的公钥，其次已保存设备的公钥）。 */
    fun currentHostKey(): String? = hostKey ?: app.devices.get(code)?.hostKey

    /** 按 code 或已校验的 hostKey 查找对应的已保存设备（兼容局域网 / Tailscale 直连与 6 位码去重后的跨通道解锁）。 */
    private fun resolveDevice() =
        app.devices.get(code)
            ?: currentHostKey()?.lowercase()?.let { hk ->
                app.devices.flow.value.firstOrNull { it.hostKey?.equals(hk, ignoreCase = true) == true }
            }

    /** 读写锁屏凭据保险箱时使用的主设备 code（优先匹配已存有凭据的 code，否则使用归并后的设备 code）。 */
    fun effectiveUnlockCode(): String {
        val hk = currentHostKey()
        val devCode = resolveDevice()?.code
        if (hk != null) {
            if (app.unlockVault.hasCredential(code, hk)) return code
            if (devCode != null && devCode != code && app.unlockVault.hasCredential(devCode, hk)) return devCode
        }
        return devCode ?: code
    }

    private fun loadSavedUnlockSecret(): String? {
        val hk = currentHostKey() ?: return null
        app.unlockVault.load(code, hk)?.let { return it }
        val devCode = resolveDevice()?.code
        if (devCode != null && devCode != code) {
            app.unlockVault.load(devCode, hk)?.let { return it }
        }
        return null
    }

    /** 是否已为当前电脑保存了与当前公钥绑定的锁屏凭据。 */
    fun hasSavedUnlock(): Boolean = loadSavedUnlockSecret() != null

    /**
     * 首次收到锁屏状态后，按该设备的「连接时自动解锁」设置尝试一次。
     * 会话内重新锁屏由用户手动解锁。
     */
    private fun maybeAutoUnlock() {
        if (viewOnly || closed || sid < 0 || autoUnlockChecked || phase.value !is Phase.Live || transferOnly) return
        if (os != OsKind.WINDOWS && os != OsKind.MAC) return
        autoUnlockChecked = true
        if (!hostLocked.value) return
        val dev = resolveDevice() ?: return
        if (!dev.autoUnlock) return
        val secret = loadSavedUnlockSecret() ?: return
        sendUnlock(secret, dev.unlockAutoSubmit, if (os == OsKind.MAC) "password" else dev.unlockMethod.wire)
    }

    /** 用户手动点击「一键解锁电脑」：无论自动解锁开关是否开启都立即执行一次解锁。 */
    fun unlockNow(): Boolean {
        if (viewOnly || closed || sid < 0 || unlockBusy.value) return false
        val secret = loadSavedUnlockSecret() ?: return false
        val dev = resolveDevice()
        val submit = dev?.unlockAutoSubmit ?: true
        val method = if (os == OsKind.MAC) "password" else dev?.unlockMethod?.wire ?: "auto"
        sendUnlock(secret, submit, method)
        return true
    }

    private fun sendUnlock(secret: String, submit: Boolean, method: String) {
        unlockBusy.value = true
        unlockBusyJob?.cancel()
        scope.launch(Dispatchers.IO) {
            command { Commands.unlock(it, secret, submit, method) }
        }
        unlockBusyJob = scope.launch {
            delay(UNLOCK_BUSY_TIMEOUT_MS)
            unlockBusy.value = false
        }
    }

    /** 向远端 Windows 主机发送电源控制指令（lock / sleep / restart / shutdown）。 */
    fun sendPower(action: String): Boolean {
        if (action !in setOf("lock", "sleep", "restart", "shutdown")) return false
        if (!PowerEligibility.canSend(
                os = os,
                paired = saved != null,
                live = phase.value == Phase.Live,
                monitorMode = monitorMode,
                viewOnly = viewOnly,
                supportsPower = hello.value?.supportsPower == true,
            )) return false
        val h = handle
        val s = sid
        if (h == 0L || s < 0 || closed) return false
        return !Native.ctlCall(h, Commands.power(s, action).toString()).contains("\"err\"")
    }

    /** 发送远端文件系统请求（走大块通道）。 */
    fun sendFs(reqId: Int, req: JSONObject): Boolean {
        val h = handle
        val s = sid
        if (h == 0L || s < 0 || closed) return false
        return !Native.ctlCall(h, Commands.fs(s, reqId, req).toString()).contains("\"err\"")
    }

    /** 发送远端终端控制命令（open / input / resize / close）。 */
    fun sendTerm(ctrl: JSONObject): Boolean {
        val h = handle
        val s = sid
        if (h == 0L || s < 0 || closed) return false
        return !Native.ctlCall(h, Commands.term(s, ctrl).toString()).contains("\"err\"")
    }

    /** 网卡变化时先验证现有通道。失效的纯直连也能走正常重连流程。 */
    fun onNetworkChanged() {
        if (closed) return
        lastNetworkChangeMs = SystemClock.elapsedRealtime()
        if (_phase.value != Phase.Live) {
            signal()
            return
        }
        command { Commands.networkChanged(it) }
        retryDirect(auto = true)
    }

    /** 当前处于中转时，主动请求被控端跳过退避立即发起新一轮 P2P 探测与无感切换。 */
    fun retryDirect(auto: Boolean = false) {
        val h = handle
        val s = sid
        if (h == 0L || s < 0 || closed || (directAddr != null && reconnectCode == null) || _phase.value != Phase.Live) return
        val st = stats.value
        if (st != null && st.direct && st.pathKind != PathKind.RELAY) return
        val now = SystemClock.elapsedRealtime()
        val minGap = if (auto) 5_000L else 1_500L
        if (now - lastDirectRetryAtMs < minGap) return
        lastDirectRetryAtMs = now
        directRetrying.value = true
        scope.launch(Dispatchers.IO) {
            runCatching { Native.ctlCall(h, Commands.retryDirect(s).toString()) }
            delay(4_500L)
            if (SystemClock.elapsedRealtime() - lastDirectRetryAtMs >= 4_400L) {
                directRetrying.value = false
            }
        }
    }

    /** 现在能不能把手机上的文件放进对方的剪贴板（连着） */
    fun canOfferFiles() = handle != 0L && sid >= 0 && !closed && _phase.value == Phase.Live

    /**
     * 手机上分享给 Airhand 的文件（[ClipFiles.offer]）：放进对方的剪贴板。文件描述符不管成不成都归这里：
     * 交给 Rust 就由 Rust 关（出错时也是），没连着时在这里关。没放成返回 false
     */
    fun offerFiles(files: JSONArray, dropHint: JSONObject? = null): Boolean {
        val h = handle
        val s = sid
        if (h == 0L || s < 0 || closed) {
            ClipFiles.closeFds(files)
            return false
        }
        val cmd = JSONObject().put("cmd", "offerFiles").put("sid", s).put("files", files)
        if (dropHint != null) {
            cmd.put("dropHint", dropHint)
        }
        return !Native.ctlCall(h, cmd.toString()).contains("\"err\"")
    }

    /** 检查当前会话是否仍在发送或接收文件，供后台轻连接空闲超时回收判定。 */
    fun isFilesBusy(): Boolean {
        val h = handle
        val s = sid
        if (h == 0L || s < 0 || closed) return false
        val r = runCatching { JSONObject(Native.ctlCall(h, Commands.filesBusy(s).toString())) }.getOrNull()
        return r?.optBoolean("ok", false) == true
    }

    fun openScanDrop(): Boolean {
        val h = handle
        val s = sid
        if (h == 0L || s < 0 || closed) return false
        val cmd = JSONObject().put("cmd", "openScanDrop").put("sid", s)
        return !Native.ctlCall(h, cmd.toString()).contains("\"err\"")
    }

    private fun currentSettings(): Quality {
        val q = quality.value.let { it.copy(maxShort = decodableMaxShort(it), drawCursor = monitorMode) }
        return if (background) q.copy(fps = BACKGROUND_FPS) else q
    }

    /**
     * 本机解码器放得下的短边上限。电视的硬件解码器常常只到 1080p，或者不认竖着的尺寸，
     * 竖屏手机原样的 1080×2400 发过来就一直黑屏：按对方屏幕的尺寸（和收到过的放不下的画面）缩小一些。
     * 双指放大着时先放宽到放大后需要的（见 [setZoom]，不会比画质设置里的低）。界面上的画质选择不变。
     */
    private fun decodableMaxShort(q: Quality): Int {
        var s = q.maxShort
        displays.value.firstOrNull { it.index == currentDisplay.value }?.let { d ->
            if (!manualResolution) {
                zoomShown?.let { (w, h) -> s = VideoFit.looser(s, VideoFit.zoomMaxShort(d.width, d.height, w, h)) }
            }
            s = VideoDecoder.fitMaxShort(q.codec, d.width, d.height, s)
        }
        frameLimit?.let { (c, limit) -> if (c == q.codec) s = VideoFit.stricter(s, limit) }
        return s
    }

    /** 画面太大、本机解码器放不下（对方报的屏幕尺寸可能是逻辑尺寸，比实际画面小）：请对方缩小 */
    private fun onTooLarge(c: Codec, w: Int, h: Int) {
        val limit = VideoDecoder.fitMaxShort(c, w, h, 0)
        if (limit == 0) return
        val prev = frameLimit?.takeIf { it.first == c }?.second ?: 0
        frameLimit = c to VideoFit.stricter(prev, limit)
        Log.i(TAG, "${w}x$h doesn't fit the ${c.label} decoder, asking for a short side of at most ${frameLimit?.second}")
        refreshSettings()
    }

    /** 读取当前设备屏幕像素、DPI 与刷新率，用于握手前分辨率预协商（与 SessionActivity 口径一致，消除首帧后二次重协商） */
    private fun currentDisplayPrefJson(): JSONObject {
        val matchClient = !viewOnly && adaptiveResolution.value
        val pref = lastDisplayPref
        if (pref != null && pref[0] > 0 && pref[1] > 0) {
            return Commands.displaySpec(pref[0], pref[1], pref[2], pref[3], matchClient)
        }
        val dm = app.resources.displayMetrics
        val wm = app.getSystemService(Context.WINDOW_SERVICE) as? WindowManager
        val (w, h) = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            runCatching {
                val bounds = wm?.currentWindowMetrics?.bounds
                if (bounds != null && bounds.width() > 0 && bounds.height() > 0) {
                    bounds.width() to bounds.height()
                } else {
                    dm.widthPixels to dm.heightPixels
                }
            }.getOrDefault(dm.widthPixels to dm.heightPixels)
        } else {
            runCatching {
                val real = android.util.DisplayMetrics()
                @Suppress("DEPRECATION")
                wm?.defaultDisplay?.getRealMetrics(real)
                if (real.widthPixels > 0 && real.heightPixels > 0) {
                    real.widthPixels to real.heightPixels
                } else {
                    dm.widthPixels to dm.heightPixels
                }
            }.getOrDefault(dm.widthPixels to dm.heightPixels)
        }
        val rawHz = runCatching {
            @Suppress("DEPRECATION")
            wm?.defaultDisplay?.refreshRate ?: quality.value.fps.toFloat()
        }.getOrDefault(quality.value.fps.toFloat())
        val hz = VirtualDisplaySpec.snapHz(rawHz)
        lastDisplayPref = intArrayOf(w, h, dm.densityDpi, hz)
        return Commands.displaySpec(w, h, dm.densityDpi, hz, matchClient)
    }

    /** 运行中屏幕旋转或分屏尺寸变化时防抖重协商（不销毁 Surface，不中断会话） */
    fun updateDisplayPref(width: Int, height: Int, dpi: Int, refreshHz: Int) {
        if (width <= 0 || height <= 0) return
        if (windowPixels.value != (width to height)) {
            windowPixels.value = width to height
            scheduleExtendResize()
        }
        val hz = refreshHz.coerceIn(30, VirtualDisplaySpec.MAX_HZ)
        val prev = lastDisplayPref
        if (prev != null && prev[0] == width && prev[1] == height && prev[2] == dpi && prev[3] == hz) return
        lastDisplayPref = intArrayOf(width, height, dpi, hz)
        if (_phase.value != Phase.Live || sid < 0 || closed) return
        if (viewOnly || !adaptiveResolution.value) return
        displayPrefJob?.cancel()
        displayPrefJob = scope.launch {
            delay(250)
            sendDisplayPreference()
        }
    }

    /** 开关自适应分辨率（匹配控制端全屏）：记住偏好并在会话中实时下发给被控端 */
    fun setAdaptiveResolution(on: Boolean) {
        if (viewOnly) return
        adaptiveResolution.value = on
        app.updateSettings { it.copy(adaptiveResolution = on) }
        displayPrefJob?.cancel()
        sendDisplayPreference()
    }

    private fun sendDisplayPreference() {
        if (viewOnly || monitorMode || _phase.value != Phase.Live || sid < 0 || closed) return
        val pref = lastDisplayPref
        val dm = app.resources.displayMetrics
        val w = pref?.get(0)?.takeIf { it > 0 } ?: dm.widthPixels
        val h = pref?.get(1)?.takeIf { it > 0 } ?: dm.heightPixels
        val dpi = pref?.get(2)?.takeIf { it > 0 } ?: dm.densityDpi
        val hz = pref?.get(3)?.takeIf { it > 0 } ?: quality.value.fps.coerceIn(30, VirtualDisplaySpec.MAX_HZ)
        command { Commands.displayPref(it, w, h, dpi, hz, adaptiveResolution.value) }
    }

    /** 实际要发的设置变了（对方屏幕变了、解码器放不下）就发给对方 */
    private fun refreshSettings() {
        if (currentSettings() != sentSettings) sendSettings()
    }

    private fun sendSettings() {
        val s = currentSettings()
        sentSettings = s
        command { Commands.settings(it, s) }
    }

    // ───────────────────────────── 命令 ─────────────────────────────

    /** 给当前会话发命令（[Commands]，`make` 拿到会话的 sid）。没连上时丢掉 */
    private fun command(make: (sid: Int) -> JSONObject) {
        val h = handle
        val s = sid
        if (h == 0L || s < 0 || closed) return
        val cmd = make(s)
        val r = Native.ctlCall(h, cmd.toString())
        if (r.contains("\"err\"")) Log.w(TAG, "${cmd.optString("cmd")} failed: $r")
    }

    fun setDisplayMaxHz(hz: Float) {
        decoder.setDisplayMaxHz(hz)
    }

    fun setSurface(surface: Surface?) {
        decoder.setTargetFps(if (background) 0 else quality.value.fps)
        decoder.setSurface(surface)
    }

    /** 输入事件（触控、键盘）。`now=false` 的会和后面的鼠标移动合并 */
    fun input(events: List<Any>, now: Boolean = true) {
        if (!viewOnly && _phase.value == Phase.Live) {
            sync.noteInput()
            sender.send(events, now)
        }
    }

    /** 单个物理按键零分配直通发送（无 JSON 构造、无线程切换） */
    fun key(code: String, down: Boolean) {
        if (!viewOnly && _phase.value == Phase.Live) {
            sync.noteInput()
            sender.sendKey(code, down)
        }
    }

    /** 鼠标绝对坐标零分配直通发送 */
    fun mouseMove(x: Float, y: Float) {
        if (!viewOnly && _phase.value == Phase.Live) {
            sync.noteInput()
            sender.sendMouseMove(x, y)
        }
    }

    /** 鼠标相对位移零分配直通发送 */
    fun mouseDelta(dx: Int, dy: Int) {
        if (!viewOnly && _phase.value == Phase.Live) {
            sync.noteInput()
            sender.sendMouseDelta(dx, dy)
        }
    }

    /** 鼠标按键零分配直通发送 */
    fun mouseButton(button: String, down: Boolean) {
        if (!viewOnly && _phase.value == Phase.Live) {
            sync.noteInput()
            sender.sendMouseButton(button, down)
        }
    }

    /** 滚轮零分配直通发送 */
    fun wheel(dx: Int, dy: Int) {
        if (!viewOnly && _phase.value == Phase.Live) {
            sync.noteInput()
            sender.sendWheel(dx, dy)
        }
    }

    fun setQuality(q: Quality, manualLimit: Boolean? = null) {
        if (manualLimit != null) manualResolution = manualLimit
        quality.value = q
        decoder.setTargetFps(if (background) 0 else q.fps)
        sendSettings()
    }

    /** 单独调整串流帧率（最高 240 fps），保持当前清晰度并按比例调整码率上限 */
    fun setFps(fps: Int) {
        val cur = quality.value
        val clamped = fps.coerceIn(1, VirtualDisplaySpec.MAX_HZ)
        val next = if (monitorMode) {
            Preset.matchMonitor(cur)?.monitorQuality(cur.codec, clamped, cur.hdr)
        } else {
            Preset.withFrameRate(cur, clamped)
        } ?: cur.copy(fps = clamped)
        setQuality(next)
    }

    /** 无线副屏切换刷新率（最高 240 Hz）：开启状态下同步更新虚拟显示器刷新率与串流帧率，未开启时仅记录规格 */
    fun setMonitorRefreshRate(hz: Int) {
        val targetHz = hz.coerceIn(30, VirtualDisplaySpec.MAX_HZ)
        val nextSpec = extendSpec.value.copy(hz = targetHz)
        if (monitorMode || extendState.value?.active == true) {
            setExtend(nextSpec)
            setFps(targetHz)
        } else {
            setExtendSpec(nextSpec)
        }
    }

    fun setHdr(on: Boolean) {
        app.updateSettings { it.copy(hdr = on) }
        val q = quality.value
        val nextCodec = if (on && q.codec == Codec.H264) {
            usableCodecs().firstOrNull { it != Codec.H264 } ?: q.codec
        } else {
            q.codec
        }
        setQuality(q.copy(hdr = on, codec = nextCodec))
    }

    /**
     * 画面放大了 / 缩回去了（[RemoteView] 每次移动、缩放都会告诉这里，在主线程上）。
     * 放大时向对方要放大后看得清的分辨率（按档位，最多到原始分辨率，还要本机解码器放得下；码率上限不变，
     * 画面静止时几帧之内就补清楚），缩回去之后恢复画质设置里的。手指停下来一会儿才发，免得对方一直重建编码器
     */
    fun setZoom(zoomed: Boolean, shownW: Float, shownH: Float) {
        val want = if (zoomed) shownW to shownH else null
        if (want == zoomWanted) return
        zoomWanted = want
        zoomJob?.cancel()
        zoomJob = scope.launch {
            delay(ZOOM_SETTLE_MS)
            zoomShown = want
            refreshSettings()
        }
    }

    /** 双方都支持的编码格式（对方能编码、本机能硬件解码），压缩率从高到低；还没连上时为空 */
    fun usableCodecs(): List<Codec> = usableCodecs(hello.value?.codecs ?: emptyList())

    private fun usableCodecs(host: List<Codec>): List<Codec> = Codec.PRIORITY.filter { it in host && it in VideoDecoder.decodable }

    /** 要用的格式：用户在设置里选的（双方都支持时），否则双方都支持的压缩率最高的 */
    private fun pickCodec(host: List<Codec>): Codec {
        val usable = usableCodecs(host)
        val preferred = Codec.fromWire(app.settings.value.codec)
        return preferred?.takeIf { it in usable } ?: usable.firstOrNull() ?: Codec.H264
    }

    /** 选编码格式（null = 自动）：记进设置，以后的会话（包括重连）也用它 */
    fun setCodec(c: Codec?) {
        app.updateSettings { it.copy(codec = c?.wire ?: "") }
        val host = hello.value?.codecs ?: return
        val next = pickCodec(host)
        if (quality.value.codec != next) setQuality(quality.value.copy(codec = next))
    }

    fun selectDisplay(index: Int) {
        command { Commands.display(it, index) }
    }

    fun setAudio(on: Boolean) {
        audioOn.value = on
        if (on) scheduleAudio() else stopAudio()
    }

    /** 静音/恢复被控端本机扬声器（仅控制端播放），记住偏好并实时下发给被控端 */
    fun setMuteHostAudio(muted: Boolean) {
        if (viewOnly) return
        muteHostAudioOn.value = muted
        app.updateSettings { it.copy(muteHostAudio = muted) }
        scope.launch(Dispatchers.IO) {
            command { Commands.muteHostAudio(it, muted) }
        }
    }

    /**
     * 打开 / 关闭对方的防窥模式：对方所有的显示器黑屏、键盘鼠标不起作用，只有控制端看得到、操作得了。
     * 先显示成正在打开 / 已关闭，对方换好了再说（Windows 换成虚拟显示器要几秒）。对方还没说它的状态时只记下来
     */
    fun setPrivacy(on: Boolean) {
        if (viewOnly) return
        val s = privacyState.value
        if (s != null && !s.usable) return
        privacyWanted = on
        if (s == null || handle == 0L || sid < 0 || closed) return
        command { Commands.privacy(it, on) }
        privacyDetail.value = null
        privacyState.value = if (on) PrivacyState.STARTING else PrivacyState.OFF
    }

    /** 首次进入显示器菜单时用当前设备屏幕尺寸初始化一次扩展副屏默认规格 */
    fun seedExtendSpec(spec: VirtualDisplaySpec) {
        if (extendSpecSeeded) return
        extendSpecSeeded = true
        if (extendWanted == null && extendState.value?.active != true) {
            extendSpec.value = spec
        }
    }

    /** 屏幕旋转、折叠或分屏时只更新本会话创建的副屏。手动模式沿用选定的长短边。 */
    private fun scheduleExtendResize() {
        resizeExtendJob?.cancel()
        val (w, h) = windowPixels.value ?: return
        if (extendWanted == null) {
            if (extendSpecSeeded) {
                extendSpec.value = extendSpec.value.adaptedTo(
                    w, h, followScreen.value, rotateExtend.value, oppositeOrientation,
                )
            }
            return
        }
        if (extendState.value != ExtendState.ON) return
        resizeExtendJob = scope.launch {
            delay(350)
            if (closed || _phase.value != Phase.Live ||
                extendWanted == null || extendState.value != ExtendState.ON
            ) return@launch
            val current = extendSpec.value
            val next = current.adaptedTo(w, h, followScreen.value, rotateExtend.value, oppositeOrientation)
            if (next != current) setExtend(next)
        }
    }

    fun chooseExtendSize(spec: VirtualDisplaySpec, follow: Boolean) {
        resizeExtendJob?.cancel()
        followScreen.value = follow
        windowPixels.value?.let { (w, h) ->
            oppositeOrientation = (w > h) != (spec.width > spec.height)
        }
        val state = extendState.value
        if (state?.active == true || (monitorMode && state?.usable == true)) {
            // Reapplying the same size also retries a rejected or interrupted switch.
            setExtend(spec)
        } else if (spec != extendSpec.value) {
            setExtendSpec(spec)
        }
    }

    fun startSelectedDisplay() {
        if (viewOnly || extendState.value?.usable != true) return
        val spec = extendSpec.value
        setExtend(spec)
        if (spec.hz > 60 && quality.value.fps < spec.hz) setFps(spec.hz)
    }

    /** 更新本会话选中的扩展副屏规格（开启中则立即切换，未开启时仅记住选择） */
    fun setExtendSpec(spec: VirtualDisplaySpec) {
        extendSpecSeeded = true
        extendSpec.value = spec
        if (extendState.value?.active == true) setExtend(spec)
    }

    /**
     * 开启 / 调整 / 关闭对方的扩展虚拟显示器（无线副屏）：对方保留本机物理显示器，同时新增一块指定分辨率的虚拟副屏，
     * 开启成功后会自动切换到这块副屏。spec 为 null 时关闭虚拟副屏
     */
    fun setExtend(spec: VirtualDisplaySpec?) {
        if (viewOnly && !monitorMode) return
        val s = extendState.value
        if (s != null && !s.usable) return
        if (spec != null) {
            extendSpecSeeded = true
            extendSpec.value = spec
        }
        extendWanted = spec
        if (s == null || handle == 0L || sid < 0 || closed) return
        command { Commands.extend(it, spec) }
        extendDetail.value = null
        if (spec == null) extendDisplay.value = null
        extendState.value = if (spec != null) ExtendState.STARTING else ExtendState.OFF
    }

    @Synchronized
    fun setAvSync(on: Boolean) {
        avSyncOn.value = on
        app.updateSettings { it.copy(avSync = on) }
        sync.setEnabled(on && audio != null)
        decoder.refreshTiming()
    }

    @Synchronized
    private fun startAudio(forSid: Int) {
        if (closed || background || !audioOn.value || forSid < 0 || forSid != sid ||
            _phase.value != Phase.Live || !firstFrameDecoded
        ) return
        if (audio != null) return
        audioError.value = null
        val token = sync.reset()
        audioToken = token
        sync.setEnabled(avSyncOn.value)
        audio = AudioPlayer(sync, token) { error ->
            synchronized(this) {
                if (audioToken == token) {
                    audioError.value = error
                    audio = null
                    audioToken = sync.reset()
                    sync.setEnabled(false)
                    decoder.refreshTiming()
                }
            }
        }
        command { Commands.audio(it, true) }
    }

    @Synchronized
    private fun stopAudio() {
        command { Commands.audio(it, false) }
        audio?.release()
        audio = null
        audioToken = sync.reset()
        sync.setEnabled(false)
        decoder.refreshTiming()
    }

    /** 把文本同步到对方的剪贴板（对方之后可以粘贴） */
    /** 系统操作（只有对方在 Hello 里列出的才发） */
    fun system(action: SystemAction) {
        if (hello.value?.actions?.contains(action) == true) input(listOf(Input.system(action)))
    }

    /** 将剪贴板文本/文件同步策略实时下发给被控端，在发送源头拦截不需要的推送 */
    fun syncClipboardPolicy(
        text: Boolean = app.settings.value.enableClipboardSync,
        files: Boolean = app.settings.value.enableClipboardFileSync,
    ) {
        if (monitorMode || transferOnly) return
        scope.launch(Dispatchers.IO) {
            val allow = !viewOnly
            command { Commands.clipboardPolicy(it, text = allow && text, files = allow && files) }
        }
    }

    fun sendClipboard(text: String) {
        if (!viewOnly && text.isNotEmpty()) {
            lastSyncedClipText = text
            command { Commands.clipboard(it, text) }
        }
    }

    /**
     * 当开启「自动同步剪贴板」时，在剪贴板变化或远程窗口重新获得焦点（Android 10+ 后台切回前台时才能读取剪贴板）时
     * 自动将本机新复制的文本推送给远端电脑，并用 `lastSyncedClipText` 严格去重防回环。
     */
    fun maybePushLocalClipboard() {
        if (transferOnly || viewOnly || monitorMode || closed || background || _phase.value != Phase.Live || sid < 0) return
        if (!app.settings.value.enableClipboardSync) return
        val text = app.clipboard.read()
        if (text.isNullOrEmpty() || text == lastSyncedClipText) return
        lastSyncedClipText = text
        scope.launch(Dispatchers.IO) {
            if (!viewOnly) command { Commands.clipboard(it, text) }
        }
    }

    /** 以键盘输入的方式把文本打到对方当前的输入框里 */
    fun typeText(text: String) {
        text.chunked(512).forEach { input(listOf(Input.text(it))) }
    }

    /** 立即重试（等对方上线时用户点了"重试"） */
    fun retryNow() = signal()

    /** 画面不在屏幕上（应用切到后台）：降到很低的帧率，回来时恢复并要一个关键帧 */
    fun setBackground(bg: Boolean) {
        if (background == bg) return
        background = bg
        applyBackground()
    }

    private fun applyBackground() {
        if (transferOnly) return
        decoder.setBackground(background)
        decoder.setTargetFps(if (background) 0 else quality.value.fps)
        sendSettings()
        if (background) {
            stopAudio()
        } else {
            decoder.requestResumeKeyframe()
            if (audioOn.value) scheduleAudio()
        }
    }

    fun close() {
        if (closed) return
        closed = true
        clipListener?.let { app.clipboard.removeObserver(it) }
        clipListener = null
        signal()
        val (h, s) = handle to sid
        sender.release()
        if (h != 0L && s >= 0) {
            thread(name = "airhand-close") {
                Native.ctlCall(h, Commands.disconnect(s).toString())
            }
        }
        stopAudio()
        synchronized(settleLock) {
            settleJob?.cancel()
            settleJob = null
        }
        decoder.release()
        scope.cancel()
        if (_phase.value !is Phase.Failed) _phase.value = Phase.Closed
    }

    companion object {
        private const val TAG = "airhand"
        private const val FIRST_SERVER_WAIT_MS = 12_000L
        private const val RETRY_MS = 800L
        private const val OFFLINE_RECHECK_MS = 60_000L
        private const val BACKGROUND_FPS = 2

        /** 放大的手势停下来这么久才按新的大小要分辨率 */
        private const val ZOOM_SETTLE_MS = 400L
        /** 单次锁屏解锁注入的兜底复位时间（高延迟 RTT + 唤醒 + Windows 校验最长窗口，正常由被控端即时回执提前结束） */
        private const val UNLOCK_BUSY_TIMEOUT_MS = 12_000L

        /** 首帧解码后的有界稳态预热窗口（确保直连、编码器/分辨率切换、BBR 与音频同步稳定后再揭幕） */
        private const val MAX_SETTLE_AFTER_FIRST_FRAME_MS = 2_200L
        /** 当 P2P 打洞已进入 disco / connected 阶段即将切直连时，略放宽揭幕上限避免抢跑在中继→直连切换瞬间揭幕 */
        private const val MAX_SETTLE_WITH_HANDOFF_MS = 3_500L
        private const val DIRECT_PROBING_WAIT_MS = 1_500L
        private const val DIRECT_HANDOFF_WAIT_MS = 3_000L
        private const val DIRECT_CONNECTED_WAIT_MS = 3_200L
        private const val DIRECT_CONNECTED_STATIC_GRACE_MS = 650L
        private const val DIRECT_WARMUP_MS = 450L
        private const val DIRECT_WARMUP_FRAMES = 6
        private const val MIN_AUDIO_WARMUP_MS = 220L
        private const val RELAY_WARMUP_MS = 450L
        private const val CODEC_SETTLE_MAX_MS = 1_200L
        private const val DISPLAY_SETTLE_MS = 350L
        private const val SETTLE_POLL_MS = 60L

        /** 光标形状：头后面的 RGBA（非预乘）→ Bitmap */
        fun cursorBitmap(b: ByteArray, w: Int, h: Int): Bitmap? {
            var o = Media.payload(b)
            if (w == 0 || h == 0 || b.size < o + w * h * 4) return null
            val px = IntArray(w * h)
            for (i in px.indices) {
                px[i] = Color.argb(b[o + 3].toInt() and 0xff, b[o].toInt() and 0xff, b[o + 1].toInt() and 0xff, b[o + 2].toInt() and 0xff)
                o += 4
            }
            return Bitmap.createBitmap(px, w, h, Bitmap.Config.ARGB_8888)
        }

        /**
         * 连接握手初始编码格式：优先用户手动指定的格式（若本机可解），否则按 [Codec.PRIORITY] 选本机支持的最高效格式。
         * 注意必须按 [Codec.PRIORITY] 顺序查找，避免先按 `Codec.entries` 选成 H.264 后在 Hello 阶段中途切 AV1 导致首帧切换抖动。
         */
        internal fun initialCodec(preferredWire: String, decodable: List<Codec>): Codec {
            val preferred = Codec.fromWire(preferredWire)?.takeIf { it in decodable }
            return preferred ?: Codec.PRIORITY.firstOrNull { it in decodable } ?: Codec.H264
        }
    }
}

private fun JSONArray?.strings(): List<String> = if (this == null) emptyList() else (0 until length()).map { optString(it) }
