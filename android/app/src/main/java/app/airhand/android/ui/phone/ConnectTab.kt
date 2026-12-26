package app.airhand.android.ui.phone

import android.app.Activity
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.Bolt
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.DevicesOther
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.GridView
import androidx.compose.material.icons.outlined.KeyboardArrowDown
import androidx.compose.material.icons.outlined.KeyboardArrowRight
import androidx.compose.material.icons.outlined.Lan
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.LockOpen
import androidx.compose.material.icons.outlined.Bedtime
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Monitor
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material.icons.outlined.PowerSettingsNew
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.RestartAlt
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material.icons.outlined.ViewAgenda
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import app.airhand.android.core.Codec
import kotlin.math.abs
import kotlin.math.floor
import kotlin.math.roundToInt
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import app.airhand.android.AirhandApp
import app.airhand.android.BuildConfig
import app.airhand.android.R
import app.airhand.android.controller.RemoteSession
import app.airhand.android.core.AirhandInvite
import app.airhand.android.core.Code
import app.airhand.android.core.DevicePreviewManager
import app.airhand.android.core.DiscoveredHost
import app.airhand.android.core.OsKind
import app.airhand.android.ui.session.PowerEligibility
import app.airhand.android.ui.DeviceArtworkPlate
import app.airhand.android.core.PathKind
import app.airhand.android.core.Preset
import app.airhand.android.core.Quality
import app.airhand.android.core.Problem
import app.airhand.android.core.QrInvite
import app.airhand.android.core.ServerState
import app.airhand.android.core.VirtualDisplaySpec
import app.airhand.android.data.SavedDevice
import app.airhand.android.host.HostState
import app.airhand.android.ui.CodeInput
import app.airhand.android.ui.ContentMaxWidth
import app.airhand.android.ui.QrImportDialog
import app.airhand.android.ui.QrScannerActivity
import app.airhand.android.ui.QrShareDialog
import app.airhand.android.ui.RemoteExplorerDialog
import app.airhand.android.ui.RemoteTerminalDialog
import app.airhand.android.ui.cardBorder
import app.airhand.android.ui.ConfirmDialog
import app.airhand.android.ui.EditTextDialog
import app.airhand.android.ui.Logo
import app.airhand.android.ui.Messages
import app.airhand.android.ui.osAccent
import app.airhand.android.ui.osIcon
import app.airhand.android.ui.pathLabelRes
import app.airhand.android.ui.PageHeader
import app.airhand.android.ui.compactPhoneLayout
import app.airhand.android.ui.ServerPill
import app.airhand.android.ui.SettingsGroupCard
import app.airhand.android.ui.YunshuSegment
import app.airhand.android.ui.YunshuSegmentedBar
import app.airhand.android.ui.YunshuSwitch
import app.airhand.android.ui.DiscoveredSshPeer
import app.airhand.android.ui.SshConnectTabPanel
import app.airhand.android.ui.SshHostEditorDialog
import app.airhand.android.ui.SshHostProfile
import app.airhand.android.ui.classifySshNetwork
import app.airhand.android.ui.discoverAndroidSshPeers
import app.airhand.android.ui.sshNetColors
import app.airhand.android.ui.theme.LocalAirhandDark
import app.airhand.android.ui.theme.Mono
import app.airhand.android.ui.session.SessionActivity
import app.airhand.android.ui.session.deviceMaxRefreshHz
import app.airhand.android.ui.theme.Brand
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private data class PairingPrompt(
    val target: String,
    val problem: Problem,
    val monitorMode: Boolean,
    val viewOnly: Boolean,
    val directAddr: String? = null,
    val hostKey: String? = null,
)

/**
 * 规范化局域网 / Tailscale 直连地址：
 * `DiscoveredHost.addrs` 已包含 `ip:port` 或 `[ipv6]:port`，绝不能对已带端口的 IPv4 再次加方括号或二次拼接 `:4434`。
 */
internal fun formatDirectEndpoint(rawAddr: String, defaultPort: Int = 4434): String {
    var s = rawAddr.trim()
    if (s.isEmpty()) return ""
    // 自愈旧版误生成的 `[192.168.3.59:4434]:4434`
    if (s.startsWith("[") && s.contains("]:")) {
        val closeIdx = s.indexOf("]:")
        val inside = s.substring(1, closeIdx)
        if (inside.count { it == ':' } == 1) {
            s = inside
        } else {
            return s
        }
    }
    // 自愈手动/缓存的 `192.168.3.59:4434:4434`
    while (true) {
        val lastColon = s.lastIndexOf(':')
        if (lastColon <= 0) break
        val lastPort = s.substring(lastColon + 1).toIntOrNull() ?: break
        if (lastPort !in 1..65535) break
        val head = s.substring(0, lastColon)
        val prevColon = head.lastIndexOf(':')
        if (prevColon > 0 && !head.startsWith("[") && head.substring(0, prevColon).none { it == ':' }) {
            val firstPort = head.substring(prevColon + 1).toIntOrNull()
            if (firstPort != null && firstPort in 1..65535) {
                s = head
                continue
            }
        }
        break
    }
    if (s.startsWith("[")) {
        return if (s.contains("]:")) s else "$s:$defaultPort"
    }
    val colons = s.count { it == ':' }
    return when {
        colons == 0 -> "$s:$defaultPort"
        colons == 1 -> s // 已经是 `ipv4_or_host:port`
        else -> "[$s]:$defaultPort" // 裸 IPv6 字面量
    }
}

/**
 * "远程"页：输入控制码连接，或者点一下连接过的设备。
 *
 * 连接的过程留在这一页（按钮 / 设备上转圈），连上了才进入远程画面；连不上就在原地说明原因。
 * 连接过的设备不在线时，在设备上显示"等待上线"，对方一上线就自动连上。
 */
@Composable
fun ConnectTab(
    modifier: Modifier,
    snackbar: SnackbarHostState,
    onOpenSettings: () -> Unit,
    onScannedInvite: (AirhandInvite) -> String?,
    devicesOnly: Boolean = false,
    onOpenDevices: () -> Unit,
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val compact = compactPhoneLayout()
    val scope = rememberCoroutineScope()
    val focus = LocalFocusManager.current
    val server by app.controller.server.collectAsState()
    val settings by app.settings.flow.collectAsState()
    val activePreset = remember(settings.preset) { Preset.of(settings.preset) }
    val rawDevices by app.devices.flow.collectAsState()
    val hostState by HostState.flow.collectAsState()
    val selfHostCode = remember(hostState.code) {
        hostState.code?.takeIf { it.length == 6 }
            ?: app.hostCodes.load()?.code?.let { "%06d".format(it) }
    }
    val devices = remember(rawDevices, selfHostCode) {
        if (selfHostCode.isNullOrBlank()) rawDevices else rawDevices.filter { it.code != selfHostCode }
    }
    val session by app.session.collectAsState()
    val sessions by app.sessions.collectAsState()
    val phase = session?.phase?.collectAsState()?.value
    val previewEntries by app.devicePreviews.entries.collectAsState()
    val previewBusy by app.devicePreviews.busy.collectAsState()
    val accountState by app.account.state.collectAsState()
    val config = LocalConfiguration.current
    val screenWidthDp = config.screenWidthDp
    val isTablet = screenWidthDp >= 720
    val devicesMaxWidth = if (isTablet) 1360.dp else ContentMaxWidth
    val connectMaxWidth = if (isTablet) 920.dp else ContentMaxWidth
    val contentDp = screenWidthDp.coerceAtMost(devicesMaxWidth.value.toInt()) - 32
    val minCardDp = (204 * config.fontScale.coerceIn(1f, 1.35f)).toInt()
    val gridCols = ((contentDp + 10) / (minCardDp + 10)).coerceIn(2, 6)
    val recentCols = ((contentDp + 10) / 178).coerceIn(3, 6)
    val recentWidth = if (isTablet) ((contentDp + 10) / recentCols - 10).dp else 172.dp

    val previewTargets = remember(devicesOnly, devices) { if (devicesOnly) devices else devices.take(6) }
    val devicesKey = remember(previewTargets) { previewTargets.joinToString("|") { "${it.code}:${it.hostKey.orEmpty()}" } }
    // 始终订阅中继在线状态（#372 DevicePresence），即使关闭预览缩略图也能实时展示绿点
    DisposableEffect(Unit) {
        app.devicePreviews.acquire()
        onDispose { app.devicePreviews.release() }
    }
    LaunchedEffect(devicesOnly, settings.devicePreview, devicesKey, server, accountState.loggedIn) {
        if (previewTargets.isNotEmpty()) {
            app.devicePreviews.scheduleAll(previewTargets, force = false)
        }
    }

    var code by rememberSaveable { mutableStateOf("") }
    // 0 = 连接码（中转 / P2P），1 = 局域网 / Tailscale 直连，2 = SSH 终端
    var connectMode by rememberSaveable { mutableStateOf(if (app.settings.value.server.isBlank()) 1 else 0) }
    var watchOnly by rememberSaveable { mutableStateOf(false) }
    var directAddr by rememberSaveable { mutableStateOf("") }
    var scanningLan by remember { mutableStateOf(false) }
    var lanScanned by remember { mutableStateOf(false) }
    var lanHosts by remember { mutableStateOf<List<DiscoveredHost>>(emptyList()) }
    var error by remember { mutableStateOf<String?>(null) }
    var errorCode by remember { mutableStateOf<String?>(null) }
    var serverDetails by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf<SavedDevice?>(null) }
    var groupingDevice by remember { mutableStateOf<SavedDevice?>(null) }
    var groupingSshHost by remember { mutableStateOf<SshHostProfile?>(null) }
    var editingSshHost by remember { mutableStateOf<SshHostProfile?>(null) }
    var sshEditorOpen by remember { mutableStateOf(false) }
    var pendingSshPower by remember { mutableStateOf<Pair<SshHostProfile, String>?>(null) }
    var sshPowerResult by remember { mutableStateOf<String?>(null) }
    var scanningSsh by remember { mutableStateOf(false) }
    var discoveredSsh by remember { mutableStateOf<List<DiscoveredSshPeer>>(emptyList()) }
    var renamingDeviceGroup by remember { mutableStateOf<String?>(null) }
    val isDark = LocalAirhandDark.current
    val groupPrefs = remember { ctx.getSharedPreferences("airhand_ui_prefs", Context.MODE_PRIVATE) }
    var useGridMode by remember { mutableStateOf(groupPrefs.getBoolean("devices_grid_mode", true)) }
    fun toggleViewMode() {
        val next = !useGridMode
        useGridMode = next
        groupPrefs.edit().putBoolean("devices_grid_mode", next).apply()
    }
    val collapsedDeviceGroups = remember {
        mutableStateMapOf<String, Boolean>().apply {
            val saved = groupPrefs.getStringSet("collapsed_device_groups", emptySet()).orEmpty()
            saved.forEach { put(it, true) }
        }
    }
    fun toggleDeviceGroup(key: String) {
        val next = !(collapsedDeviceGroups[key] ?: false)
        collapsedDeviceGroups[key] = next
        val set = collapsedDeviceGroups.filterValues { it }.keys
        groupPrefs.edit().putStringSet("collapsed_device_groups", set).apply()
    }
    var unlocking by remember { mutableStateOf<SavedDevice?>(null) }
    val vaultRev by app.unlockVault.revision.collectAsState()
    // 端到端握手要用户决定的失败（要配对码 / 对方的身份变了）
    var askUser by remember { mutableStateOf<PairingPrompt?>(null) }
    var deleting by remember { mutableStateOf<SavedDevice?>(null) }
    var importQrOpen by remember { mutableStateOf(false) }
    var sharingDevice by remember { mutableStateOf<SavedDevice?>(null) }
    var confirmingPower by remember { mutableStateOf<Pair<SavedDevice, String>?>(null) }
    var explorerDevice by remember { mutableStateOf<SavedDevice?>(null) }
    var terminalDevice by remember { mutableStateOf<Pair<SavedDevice, String?>?>(null) }
    var powerBusy by remember { mutableStateOf(false) }
    var deviceQuery by rememberSaveable { mutableStateOf("") }
    // 设备分类筛选：all | win | mac | linux | mobile（与桌面端完全对齐）
    var osFilter by rememberSaveable { mutableStateOf("all") }
    val clipHasText = rememberClipHasText()

    fun devicePowerLabel(action: String): String = when (action) {
        "lock" -> ctx.getString(R.string.power_lock)
        "sleep" -> ctx.getString(R.string.power_sleep)
        "restart" -> ctx.getString(R.string.power_restart)
        else -> ctx.getString(R.string.power_shutdown)
    }

    fun executeDevicePower(d: SavedDevice, action: String) {
        if (powerBusy) return
        powerBusy = true
        val label = devicePowerLabel(action)
        val targetName = d.title().ifBlank { Code.format(d.code) }
        scope.launch {
            snackbar.showSnackbar(ctx.getString(R.string.power_sending, label, targetName))
        }
        scope.launch {
            val res = app.sendRemotePower(d, action)
            powerBusy = false
            val msg = if (res.isSuccess) {
                ctx.getString(R.string.power_sent, label, targetName)
            } else {
                ctx.getString(R.string.power_failed, label, res.exceptionOrNull()?.message ?: "error")
            }
            snackbar.showSnackbar(msg)
        }
    }

    val directScanLauncher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { res ->
        if (res.resultCode != Activity.RESULT_OK) return@rememberLauncherForActivityResult
        val raw = res.data?.getStringExtra(QrScannerActivity.EXTRA_QR_RESULT)?.trim().orEmpty()
        if (raw.isEmpty()) return@rememberLauncherForActivityResult
        val inv = QrInvite.parse(raw)
        if (inv == null) {
            scope.launch { snackbar.showSnackbar(ctx.getString(R.string.qr_invalid)) }
            return@rememberLauncherForActivityResult
        }
        if (inv is AirhandInvite.Device) code = inv.code
        val err = onScannedInvite(inv)
        if (err != null) scope.launch { snackbar.showSnackbar(err) }
    }

    fun nativeMonitorSpec(hostOs: OsKind? = null): VirtualDisplaySpec {
        val dm = ctx.resources.displayMetrics
        val hz = when (hostOs) {
            OsKind.WINDOWS, OsKind.LINUX -> deviceMaxRefreshHz(ctx)
            else -> 60
        }
        return VirtualDisplaySpec.matchScreen(dm.widthPixels, dm.heightPixels, hz = hz)
    }

    // 第一次连接失败：在原地显示原因，会话作废
    LaunchedEffect(session, phase) {
        val s = session ?: return@LaunchedEffect
        if (phase is RemoteSession.Phase.Failed) {
            error = Messages.problem(ctx, phase.reason)
            errorCode = s.code
            if (phase.reason.needsPairing) {
                askUser = PairingPrompt(s.code, phase.reason, s.monitorMode, s.viewOnly, s.directAddr, s.hostKey)
            }
            app.endSession(s)
        }
        // 连上了：这台已经在“我的设备”里，输入框清空
        if (phase is RemoteSession.Phase.Live && s.directAddr == null && Code.parse(code) == s.code) code = ""
    }

    fun connect(c: String, monitorMode: Boolean = false, viewOnly: Boolean = false) {
        val parsed = if (':' in c && app.devices.get(c) != null) c else Code.parse(c)
        if (parsed == null) {
            error = ctx.getString(R.string.problem_invalid_code)
            errorCode = c
            return
        }
        // 已经在连这台了（连点两下、输入法重复提交）
        val cur = app.session.value
        val effViewOnly = viewOnly || monitorMode
        if (cur != null && cur.code == parsed && cur.monitorMode == monitorMode && cur.canResume) {
            cur.setViewOnly(effViewOnly)
            if (app.sessionSuspended.value) {
                app.setSessionSuspended(false)
                ctx.startActivity(Intent(ctx, SessionActivity::class.java))
            }
            return
        }
        error = null
        errorCode = null
        val knownOs = devices.firstOrNull { it.code == parsed }?.hostOs?.let(OsKind::of)
        app.startSession(
            parsed,
            viewOnly = effViewOnly,
            monitorMode = monitorMode,
            initialExtend = if (monitorMode) nativeMonitorSpec(knownOs) else null,
        )
        focus.clearFocus()
    }

    fun connectDirect(addr: String, hostKey: String? = null, monitorMode: Boolean = false, hostOs: OsKind? = null) {
        val trimmed = formatDirectEndpoint(addr)
        if (trimmed.isEmpty()) return
        directAddr = trimmed
        val cur = app.session.value
        if (cur != null && cur.directAddr == trimmed && cur.monitorMode == monitorMode && cur.canResume) {
            cur.setViewOnly(watchOnly || monitorMode)
            if (app.sessionSuspended.value) {
                app.setSessionSuspended(false)
                ctx.startActivity(Intent(ctx, SessionActivity::class.java))
            }
            return
        }
        error = null
        errorCode = null
        app.startDirectSession(
            addr = trimmed,
            viewOnly = watchOnly || monitorMode,
            hostKey = hostKey,
            monitorMode = monitorMode,
            initialExtend = if (monitorMode) nativeMonitorSpec(hostOs) else null,
        )
        focus.clearFocus()
    }

    fun scanLanHosts() {
        if (scanningLan) return
        scanningLan = true
        lanScanned = false
        lanHosts = emptyList()
        scope.launch {
            val hints = buildList {
                addAll(app.settings.value.cachedPeerDirectAddrs)
                devices.forEach { d ->
                    d.hostName.trim().takeIf { it.isNotEmpty() }?.let { add(it) }
                }
                directAddr.trim().takeIf { it.isNotEmpty() }?.let { add(it) }
            }.distinct()
            try {
                val found = withContext(Dispatchers.IO) { app.controller.discoverLan(900, hints) }
                lanHosts = found
                app.devicePreviews.noteLanDiscovered(found)
                lanScanned = true
            } finally {
                scanningLan = false
            }
        }
    }

    val busyCode = session?.code.takeIf { phase is RemoteSession.Phase.Connecting }
    val waitingCode = session?.code.takeIf { phase is RemoteSession.Phase.WaitingHost }
    val filteredDevices = remember(devices, deviceQuery, osFilter) {
        val q = deviceQuery.trim()
        val digits = q.filterNot { it.isWhitespace() || it == '-' }
        devices.filter { d ->
            val matchText = q.isEmpty() ||
                d.title().contains(q, ignoreCase = true) ||
                d.hostName.contains(q, ignoreCase = true) ||
                (d.group?.contains(q, ignoreCase = true) == true) ||
                d.hostOs.contains(q, ignoreCase = true) ||
                d.code.contains(q, ignoreCase = true) ||
                (digits.isNotEmpty() && digits.all(Char::isDigit) && d.code.contains(digits))
            if (!matchText) return@filter false
            val k = OsKind.of(d.hostOs)
            when (osFilter) {
                "win" -> k == OsKind.WINDOWS
                "mac" -> k == OsKind.MAC
                "linux" -> k == OsKind.LINUX
                "mobile" -> k == OsKind.ANDROID || k == OsKind.IOS
                else -> true
            }
        }
    }
    val winCount = remember(devices) { devices.count { OsKind.of(it.hostOs) == OsKind.WINDOWS } }
    val macCount = remember(devices) { devices.count { OsKind.of(it.hostOs) == OsKind.MAC } }
    val linuxCount = devices.count { OsKind.of(it.hostOs) == OsKind.LINUX } + app.ssh.hosts.size
    val mobileCount = remember(devices) {
        devices.count { OsKind.of(it.hostOs).let { k -> k == OsKind.ANDROID || k == OsKind.IOS } }
    }
    val totalCount = devices.size + app.ssh.hosts.size
    // Keep an active empty filter reachable when a peer disappears.
    val allLabel = stringResource(R.string.device_filter_all)
    val mobileLabel = stringResource(R.string.device_filter_mobile)
    val filters = buildList {
        add("all" to "$allLabel ($totalCount)")
        if (winCount > 0 || osFilter == "win") add("win" to "Windows ($winCount)")
        if (macCount > 0 || osFilter == "mac") add("mac" to "macOS ($macCount)")
        if (linuxCount > 0 || osFilter == "linux") add("linux" to "Linux ($linuxCount)")
        if (mobileCount > 0 || osFilter == "mobile") add("mobile" to "$mobileLabel ($mobileCount)")
    }
    val showSshSection = osFilter == "all" || osFilter == "linux"

    LazyColumn(
        modifier.fillMaxSize(),
        horizontalAlignment = Alignment.CenterHorizontally,
        contentPadding = PaddingValues(bottom = 28.dp),
    ) {
        item {
            PageHeader(
                title = stringResource(if (devicesOnly) R.string.my_devices else R.string.app_name),
                leading = if (devicesOnly) null else ({ Logo(if (compact) 24.dp else 30.dp) }),
                actions = {
                    if (devicesOnly) {
                        if (devices.isNotEmpty()) {
                            IconButton(onClick = { toggleViewMode() }) {
                                Icon(
                                    if (useGridMode) Icons.Outlined.ViewAgenda else Icons.Outlined.GridView,
                                    contentDescription = null,
                                )
                            }
                        }
                        val canRefreshPreviews = devices.isNotEmpty() && (settings.devicePreview || server is ServerState.Connected)
                        if (showSshSection || canRefreshPreviews) {
                            IconButton(
                                onClick = {
                                    if (canRefreshPreviews) {
                                        app.devicePreviews.scheduleAll(devices, force = true)
                                    }
                                    if (showSshSection && !scanningSsh) {
                                        scanningSsh = true
                                        scope.launch {
                                            discoveredSsh = discoverAndroidSshPeers(app)
                                            scanningSsh = false
                                        }
                                    }
                                },
                            ) {
                                if (scanningSsh || previewBusy) {
                                    CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                                } else {
                                    Icon(
                                        Icons.Outlined.Refresh,
                                        stringResource(R.string.device_refresh_previews),
                                    )
                                }
                            }
                        }
                        if (showSshSection) {
                            IconButton(
                                onClick = {
                                    editingSshHost = null
                                    sshEditorOpen = true
                                },
                            ) {
                                Icon(Icons.Outlined.Add, "添加 SSH 主机")
                            }
                        }
                    } else {
                        IconButton(onClick = { directScanLauncher.launch(Intent(ctx, QrScannerActivity::class.java)) }) {
                            Icon(Icons.Outlined.QrCodeScanner, stringResource(R.string.qr_scan))
                        }
                        Spacer(Modifier.width(4.dp))
                        ServerPill(server, onClick = if (BuildConfig.LOCK_SERVERS) null else ({ serverDetails = true }))
                    }
                },
            )
        }

        if (!devicesOnly) {
            item {
                val modeIcon = when (connectMode) {
                    1 -> Icons.Outlined.Lan
                    2 -> Icons.Outlined.Terminal
                    else -> Icons.Outlined.Bolt
                }
                val modeSegments = listOf(
                    YunshuSegment(stringResource(R.string.connect_mode_relay), Icons.Outlined.Bolt),
                    YunshuSegment(stringResource(R.string.connect_mode_direct), Icons.Outlined.Lan),
                    YunshuSegment("SSH", Icons.Outlined.Terminal),
                )
                Card(
                Modifier
                    .widthIn(max = connectMaxWidth)
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 6.dp),
                shape = RoundedCornerShape(26.dp),
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
                elevation = CardDefaults.cardElevation(defaultElevation = if (isDark) 0.dp else 2.5.dp),
                border = cardBorder(alpha = if (isDark) 0.42f else 0.34f),
            ) {
                Column(Modifier.padding(horizontal = 18.dp, vertical = if (isTablet) 12.dp else 18.dp)) {
                    Row(
                        Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Box(
                            Modifier
                                .size(38.dp)
                                .clip(RoundedCornerShape(13.dp))
                                .background(
                                    Brush.linearGradient(
                                        listOf(
                                            MaterialTheme.colorScheme.primary.copy(alpha = if (isDark) 0.24f else 0.14f),
                                            Brand.accent.copy(alpha = if (isDark) 0.14f else 0.08f),
                                        ),
                                    ),
                                ),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(modeIcon, null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(19.dp))
                        }
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(
                                stringResource(R.string.connect_title),
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Text(
                                when (connectMode) {
                                    1 -> stringResource(R.string.connect_direct_hint)
                                    2 -> stringResource(R.string.connect_ssh_hint)
                                    else -> stringResource(R.string.connect_hint)
                                },
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        if (connectMode == 0 && busyCode == null && clipHasText) {
                            Surface(
                                onClick = {
                                    val found = Code.find(app.clipboard.read())
                                    if (found != null) {
                                        code = found
                                        connect(found, viewOnly = watchOnly)
                                    } else {
                                        scope.launch { snackbar.showSnackbar(ctx.getString(R.string.connect_no_code_in_clipboard)) }
                                    }
                                },
                                shape = CircleShape,
                                color = MaterialTheme.colorScheme.primary.copy(alpha = if (isDark) 0.18f else 0.10f),
                            ) {
                                Row(
                                    Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                                ) {
                                    Icon(Icons.Outlined.ContentPaste, null, Modifier.size(14.dp), tint = MaterialTheme.colorScheme.primary)
                                    Text(
                                        stringResource(R.string.connect_paste),
                                        style = MaterialTheme.typography.labelMedium,
                                        fontWeight = FontWeight.SemiBold,
                                        color = MaterialTheme.colorScheme.primary,
                                        maxLines = 1,
                                        softWrap = false,
                                    )
                                }
                            }
                        }
                        if (busyCode == null && !BuildConfig.LOCK_SERVERS && BuildConfig.AUTH_URL.isBlank()) {
                            IconButton(
                                onClick = { importQrOpen = true },
                                modifier = Modifier.size(36.dp),
                            ) {
                                Icon(Icons.Outlined.QrCode2, stringResource(R.string.qr_import_btn), Modifier.size(19.dp))
                            }
                        }
                    }
                    if (settings.advancedMode || app.settings.value.server.isBlank()) {
                        Spacer(Modifier.height(14.dp))
                        // 专业模式开启时显示三分段栏：控制码 | 地址直连 | SSH
                        YunshuSegmentedBar(
                            items = modeSegments,
                            selectedIndex = connectMode,
                            onSelect = { idx -> if (busyCode == null) connectMode = idx },
                            enabled = busyCode == null,
                            showIcons = !compact,
                        )
                    } else if (connectMode != 0) {
                        LaunchedEffect(Unit) { connectMode = 0 }
                    }
                    Spacer(Modifier.height(14.dp))
                    AnimatedContent(
                        targetState = connectMode,
                        transitionSpec = {
                            fadeIn(tween(180, easing = FastOutSlowInEasing)) togetherWith
                                fadeOut(tween(120, easing = FastOutSlowInEasing))
                        },
                        label = "connectModePanel",
                    ) { mode ->
                    Column(Modifier.fillMaxWidth()) {
                    if (mode == 2) {
                        SshConnectTabPanel(app.ssh)
                    } else if (mode == 0) {
                        CodeInput(
                            value = code,
                            onValueChange = {
                                code = it
                                if (errorCode != null) {
                                    error = null
                                    errorCode = null
                                }
                            },
                            onComplete = { connect(it, viewOnly = watchOnly) },
                            enabled = busyCode == null,
                            isError = error != null && errorCode == code,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        AnimatedVisibility(error != null && (errorCode == null || errorCode == code || code.isEmpty())) {
                            Text(
                                error ?: "",
                                color = MaterialTheme.colorScheme.error,
                                style = MaterialTheme.typography.bodyMedium,
                                modifier = Modifier.padding(top = 10.dp),
                            )
                        }
                    } else {
                        OutlinedTextField(
                            value = directAddr,
                            onValueChange = {
                                directAddr = it
                                if (errorCode != null) {
                                    error = null
                                    errorCode = null
                                }
                            },
                            singleLine = true,
                            enabled = busyCode == null,
                            isError = error != null && errorCode == directAddr.trim(),
                            label = { Text(stringResource(R.string.connect_direct_addr), maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis) },
                            placeholder = {
                                Text(
                                    "192.168.1.10 / pc.ts.net",
                                    maxLines = 1,
                                    softWrap = false,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            },
                            textStyle = androidx.compose.ui.text.TextStyle(fontFamily = Mono, fontSize = 13.5.sp),
                            trailingIcon = {
                                Surface(
                                    onClick = { if (!scanningLan && busyCode == null) scanLanHosts() },
                                    shape = CircleShape,
                                    color = MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.8f),
                                    modifier = Modifier.padding(end = 6.dp),
                                ) {
                                    Row(
                                        Modifier.padding(horizontal = 11.dp, vertical = 6.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                                    ) {
                                        if (scanningLan) {
                                            CircularProgressIndicator(Modifier.size(13.dp), strokeWidth = 2.dp)
                                            Text(stringResource(R.string.connect_scanning_lan), fontSize = 11.5.sp, maxLines = 1, softWrap = false)
                                        } else {
                                            Icon(Icons.Outlined.Refresh, null, Modifier.size(14.dp), tint = MaterialTheme.colorScheme.onSecondaryContainer)
                                            Text(
                                                stringResource(R.string.connect_scan_lan),
                                                fontSize = 11.5.sp,
                                                fontWeight = FontWeight.Medium,
                                                color = MaterialTheme.colorScheme.onSecondaryContainer,
                                                maxLines = 1,
                                                softWrap = false,
                                            )
                                        }
                                    }
                                }
                            },
                            shape = RoundedCornerShape(16.dp),
                            colors = OutlinedTextFieldDefaults.colors(
                                unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                focusedContainerColor = MaterialTheme.colorScheme.surfaceContainer,
                                unfocusedBorderColor = Color.Transparent,
                                focusedBorderColor = MaterialTheme.colorScheme.primary.copy(alpha = 0.55f),
                            ),
                            modifier = Modifier.fillMaxWidth(),
                        )
                        if (lanHosts.isNotEmpty()) {
                            Spacer(Modifier.height(10.dp))
                            Surface(
                                shape = RoundedCornerShape(18.dp),
                                color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.72f),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Column {
                                    lanHosts.forEachIndexed { idx, h ->
                                        if (idx > 0) {
                                            HorizontalDivider(
                                                Modifier.padding(start = 52.dp, end = 12.dp),
                                                thickness = 0.5.dp,
                                                color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                                            )
                                        }
                                        val primary = h.addrs.firstOrNull()
                                        val endpoint = primary?.let { formatDirectEndpoint(it, h.directPort) }.orEmpty()
                                        val looksTailscale = primary?.let { addr ->
                                            val clean = addr.trim().removePrefix("[").substringBefore("]")
                                            val ipOnly = if (clean.count { it == ':' } == 1) clean.substringBefore(":") else clean
                                            val parts = ipOnly.split(".")
                                            (parts.size == 4 && parts[0] == "100" && (parts[1].toIntOrNull() ?: -1) in 64..127) ||
                                                ipOnly.lowercase().startsWith("fd7a:115c:a1e0:")
                                        } == true
                                        val effectiveKind = if (looksTailscale) PathKind.TAILSCALE else h.pathKind
                                        val kindRes = when (effectiveKind) {
                                            PathKind.TAILSCALE -> R.string.path_tailscale
                                            PathKind.LAN -> R.string.path_lan
                                            PathKind.P2P -> R.string.path_p2p
                                            PathKind.RELAY -> R.string.path_relayed
                                        }
                                        Row(
                                            Modifier
                                                .fillMaxWidth()
                                                .clickable(enabled = endpoint.isNotEmpty() && busyCode == null) {
                                                    directAddr = endpoint
                                                    connectDirect(endpoint, hostKey = h.hostKey, hostOs = OsKind.of(h.os))
                                                }
                                                .padding(horizontal = 12.dp, vertical = 10.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                                        ) {
                                            DeviceArtworkPlate(
                                                os = h.os,
                                                name = h.hostName,
                                                live = true,
                                                modifier = Modifier.width(50.dp).height(34.dp),
                                                cornerRadius = 7.dp,
                                                contentPadding = 3.dp,
                                            )
                                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                                Text(h.hostName, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                                Text(
                                                    endpoint,
                                                    fontFamily = Mono,
                                                    fontSize = 11.5.sp,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            }
                                            Surface(
                                                shape = CircleShape,
                                                color = MaterialTheme.colorScheme.secondaryContainer,
                                            ) {
                                                Text(
                                                    stringResource(kindRes),
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                                                    maxLines = 1,
                                                    softWrap = false,
                                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        } else if (lanScanned) {
                            Text(
                                stringResource(R.string.connect_no_lan_hosts),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(top = 8.dp),
                            )
                        }
                        AnimatedVisibility(error != null && (errorCode == null || errorCode == directAddr.trim() || directAddr.isBlank())) {
                            Text(
                                error ?: "",
                                color = MaterialTheme.colorScheme.error,
                                style = MaterialTheme.typography.bodyMedium,
                                modifier = Modifier.padding(top = 10.dp),
                            )
                        }
                    }
                    }
                    }
                    if (connectMode != 2) {
                        val direct = connectMode == 1
                        val ready = if (direct) directAddr.isNotBlank() else Code.parse(code) != null
                        val pending = busyCode ?: waitingCode
                        Spacer(Modifier.height(14.dp))
                        QualityDeck(
                            activePreset,
                            settings.codec,
                            enabled = pending == null,
                            simpleMode = !settings.advancedMode,
                        ) { chosen ->
                            app.updateSettings { it.copy(preset = chosen.id) }
                        }
                        if (app.account.enabled && app.account.state.collectAsState().value.loggedIn) {
                            Spacer(Modifier.height(6.dp))
                            Text(
                                stringResource(R.string.connect_unattended_hint),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Spacer(Modifier.height(12.dp))
                        Surface(
                            shape = RoundedCornerShape(16.dp),
                            color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = if (isDark) 0.72f else 0.78f),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 12.dp, vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                if (!direct) {
                                    Surface(
                                        onClick = {
                                            if (pending == null && !scanningLan) {
                                                connectMode = 1
                                                scanLanHosts()
                                            }
                                        },
                                        shape = CircleShape,
                                        color = MaterialTheme.colorScheme.surfaceContainer,
                                    ) {
                                        Row(
                                            Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(5.dp),
                                        ) {
                                            Icon(
                                                Icons.Outlined.Search,
                                                null,
                                                Modifier.size(14.dp),
                                                tint = MaterialTheme.colorScheme.primary,
                                            )
                                            Text(
                                                stringResource(R.string.connect_nearby),
                                                style = MaterialTheme.typography.labelMedium,
                                                fontWeight = FontWeight.Medium,
                                                color = MaterialTheme.colorScheme.onSurface,
                                                maxLines = 1,
                                                softWrap = false,
                                            )
                                        }
                                    }
                                } else {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                                    ) {
                                        Icon(
                                            Icons.Outlined.Lan,
                                            null,
                                            Modifier.size(15.dp),
                                            tint = MaterialTheme.colorScheme.primary,
                                        )
                                        Text(
                                            stringResource(R.string.connect_mode_direct),
                                            style = MaterialTheme.typography.labelMedium,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            maxLines = 1,
                                            softWrap = false,
                                        )
                                    }
                                }
                                Spacer(Modifier.weight(1f))
                                Row(
                                    modifier = Modifier
                                        .clip(CircleShape)
                                        .clickable(enabled = pending == null) { watchOnly = !watchOnly }
                                        .padding(start = 6.dp, top = 2.dp, bottom = 2.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    if (!compact) {
                                        Icon(
                                            Icons.Outlined.Visibility,
                                            null,
                                            Modifier.size(15.dp),
                                            tint = if (watchOnly) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                    Text(
                                        stringResource(R.string.view_only_enter),
                                        style = MaterialTheme.typography.labelMedium,
                                        fontWeight = if (watchOnly) FontWeight.SemiBold else FontWeight.Medium,
                                        color = if (watchOnly) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                        softWrap = false,
                                    )
                                    YunshuSwitch(
                                        checked = watchOnly,
                                        enabled = pending == null,
                                        onCheckedChange = { watchOnly = it },
                                    )
                                }
                            }
                        }
                        Spacer(Modifier.height(12.dp))
                        if (pending != null) {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                                Spacer(Modifier.width(8.dp))
                                Text(
                                    stringResource(if (waitingCode != null) R.string.device_waiting else R.string.connecting),
                                    modifier = Modifier.weight(1f),
                                    style = MaterialTheme.typography.bodyMedium,
                                )
                                TextButton(onClick = { app.endSession(session) }) { Text(stringResource(R.string.cancel)) }
                            }
                        } else {
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                FilledTonalButton(
                                    onClick = {
                                        if (direct) connectDirect(directAddr, monitorMode = true)
                                        else connect(code, monitorMode = true)
                                    },
                                    enabled = ready,
                                    shape = RoundedCornerShape(16.dp),
                                    contentPadding = PaddingValues(horizontal = 8.dp),
                                    modifier = Modifier.weight(1f).height(48.dp),
                                ) {
                                    if (!compact) {
                                        Icon(Icons.Outlined.Monitor, null, Modifier.size(17.dp))
                                        Spacer(Modifier.width(5.dp))
                                    }
                                    Text(
                                        stringResource(if (compact) R.string.connect_monitor_short else R.string.connect_second_monitor),
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                Button(
                                    onClick = {
                                        if (direct) connectDirect(directAddr) else connect(code, viewOnly = watchOnly)
                                    },
                                    enabled = ready,
                                    shape = RoundedCornerShape(16.dp),
                                    contentPadding = PaddingValues(horizontal = 8.dp),
                                    modifier = Modifier.weight(1f).height(48.dp),
                                ) {
                                    if (!compact) {
                                        Icon(
                                            if (watchOnly) Icons.Outlined.Visibility else Icons.Outlined.Bolt,
                                            null,
                                            Modifier.size(17.dp),
                                        )
                                        Spacer(Modifier.width(5.dp))
                                    }
                                    val label = when {
                                        watchOnly -> R.string.view_only_enter
                                        direct && !compact -> R.string.connect_direct_go
                                        else -> R.string.connect
                                    }
                                    Text(
                                        stringResource(label),
                                        fontWeight = FontWeight.SemiBold,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                        }
                    }
                }
            }
            }
        }

        // 会话还在（例如按了主页键离开了远程画面）：一键回去
        val s = session
        if (!devicesOnly && s != null && (phase is RemoteSession.Phase.Live || phase is RemoteSession.Phase.Reconnecting)) {
            item {
                ActiveSessionCard(
                    name = s.hostName.collectAsState().value.ifBlank { s.directAddr ?: Code.format(s.code) },
                    os = s.hostOs.collectAsState().value,
                    monitorMode = s.monitorMode,
                    session = s,
                    onOpen = { ctx.startActivity(Intent(ctx, SessionActivity::class.java)) },
                    onDisconnect = { app.endSession(s) },
                )
            }
        }

        if (!devicesOnly && devices.isNotEmpty()) {
            item {
                Column(Modifier.widthIn(max = devicesMaxWidth).fillMaxWidth()) {
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 17.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Text(stringResource(R.string.recent_connections), style = MaterialTheme.typography.titleSmall)
                        TextButton(onClick = onOpenDevices) {
                            Text(stringResource(R.string.my_devices))
                            Icon(Icons.Outlined.KeyboardArrowRight, null, Modifier.size(18.dp))
                        }
                    }
                    val recentSix = remember(devices) { devices.take(6) }
                    LazyRow(
                        modifier = Modifier.fillMaxWidth(),
                        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 2.dp),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        items(recentSix, key = { "recent-${it.code}" }) { device ->
                            val preview = previewEntries[app.devicePreviews.keyOf(device)]
                            val live = sessions.any {
                                it.phase.value == RemoteSession.Phase.Live &&
                                    (it.code == device.code || (!device.hostKey.isNullOrBlank() && it.hostKey.equals(device.hostKey, ignoreCase = true)))
                            }
                            val isOnline = live ||
                                preview?.status == DevicePreviewManager.Status.ONLINE ||
                                preview?.status == DevicePreviewManager.Status.LOCKED
                            val thumbBmp = if (settings.devicePreview) preview?.bitmap else null
                            val accent = osAccent(device.hostOs, MaterialTheme.colorScheme.primary)
                            Surface(
                                onClick = {
                                    if (busyCode == null && waitingCode == null) {
                                        connect(device.code, viewOnly = watchOnly)
                                    }
                                },
                                modifier = Modifier.width(recentWidth),
                                shape = RoundedCornerShape(20.dp),
                                color = MaterialTheme.colorScheme.surfaceContainer,
                                border = if (isOnline) {
                                    androidx.compose.foundation.BorderStroke(1.dp, Brand.good.copy(alpha = 0.36f))
                                } else {
                                    cardBorder(alpha = 0.45f)
                                },
                            ) {
                                Column(
                                    Modifier.padding(10.dp),
                                    verticalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Box(
                                        Modifier
                                            .fillMaxWidth()
                                            .height(88.dp)
                                            .clip(RoundedCornerShape(13.dp)),
                                    ) {
                                        if (thumbBmp != null) {
                                            Image(
                                                bitmap = thumbBmp.asImageBitmap(),
                                                contentDescription = null,
                                                contentScale = ContentScale.Crop,
                                                modifier = Modifier.fillMaxSize(),
                                            )
                                        } else {
                                            DeviceArtworkPlate(
                                                os = device.hostOs,
                                                name = device.title(),
                                                live = isOnline,
                                                modifier = Modifier.fillMaxSize(),
                                                cornerRadius = 13.dp,
                                                contentPadding = 6.dp,
                                            )
                                        }
                                        if (isOnline) {
                                            Surface(
                                                shape = CircleShape,
                                                color = Color(0x990F172A),
                                                modifier = Modifier.align(Alignment.TopStart).padding(6.dp),
                                            ) {
                                                Row(
                                                    Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                                                    verticalAlignment = Alignment.CenterVertically,
                                                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                                                ) {
                                                    Box(Modifier.size(5.dp).clip(CircleShape).background(Brand.good))
                                                    Text(
                                                        stringResource(if (live) R.string.session_active else R.string.device_status_online),
                                                        color = Color(0xFFF8FAFC),
                                                        fontSize = 9.5.sp,
                                                        fontWeight = FontWeight.SemiBold,
                                                    )
                                                }
                                            }
                                        }
                                    }
                                    Column(
                                        Modifier.padding(horizontal = 4.dp, vertical = 2.dp),
                                        verticalArrangement = Arrangement.spacedBy(2.dp),
                                    ) {
                                        Text(
                                            device.title().ifBlank { Code.format(device.code) },
                                            style = MaterialTheme.typography.titleSmall,
                                            fontSize = 14.sp,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        val detail = listOf(device.hostOs.ifBlank { Code.format(device.code) }, Messages.ago(ctx, device.lastUsed))
                                            .filter { it.isNotBlank() }
                                            .joinToString(" · ")
                                        Text(
                                            detail,
                                            style = MaterialTheme.typography.bodySmall,
                                            fontSize = 11.5.sp,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (errorCode == device.code && error != null && code != device.code) {
                                            Text(
                                                error.orEmpty(),
                                                color = MaterialTheme.colorScheme.error,
                                                style = MaterialTheme.typography.labelSmall,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if (!devicesOnly && connectMode == 0 && server is ServerState.Disconnected) {
            item {
                ServerProblemCard(
                    text = (server as ServerState.Disconnected).let { Messages.problem(ctx, it.reason) },
                    onOpenSettings = if (BuildConfig.LOCK_SERVERS) null else onOpenSettings,
                )
            }
        }

        if (devicesOnly) {
            // 与桌面端完全一致的系统分类筛选胶囊（全部 / Windows / macOS / Linux / 手机平板，均带括号数量）
            if (totalCount > 0) {
                if (isTablet) {
                    item {
                        Row(
                            modifier = Modifier
                                .widthIn(max = devicesMaxWidth)
                                .fillMaxWidth()
                                .padding(horizontal = 16.dp, vertical = 6.dp),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Row(
                                modifier = Modifier
                                    .weight(1f)
                                    .horizontalScroll(rememberScrollState()),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                filters.forEach { (id, label) ->
                                    val selected = osFilter == id
                                    Surface(
                                        onClick = { osFilter = id },
                                        shape = CircleShape,
                                        color = if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceContainerHigh,
                                    ) {
                                        Text(
                                            label,
                                            color = if (selected) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant,
                                            style = MaterialTheme.typography.labelMedium,
                                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                            maxLines = 1,
                                            softWrap = false,
                                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 7.dp),
                                        )
                                    }
                                }
                            }
                            OutlinedTextField(
                                value = deviceQuery,
                                onValueChange = { deviceQuery = it },
                                singleLine = true,
                                leadingIcon = { Icon(Icons.Outlined.Search, null, Modifier.size(18.dp)) },
                                placeholder = { Text(stringResource(R.string.device_search), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                                shape = RoundedCornerShape(18.dp),
                                colors = OutlinedTextFieldDefaults.colors(
                                    unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                    focusedContainerColor = MaterialTheme.colorScheme.surfaceContainer,
                                    unfocusedBorderColor = Color.Transparent,
                                    focusedBorderColor = MaterialTheme.colorScheme.primary.copy(alpha = 0.55f),
                                ),
                                modifier = Modifier.width((contentDp / 3).coerceIn(212, 320).dp),
                            )
                        }
                    }
                } else {
                    item {
                        Row(
                            modifier = Modifier
                                .widthIn(max = ContentMaxWidth)
                                .fillMaxWidth()
                                .horizontalScroll(rememberScrollState())
                                .padding(horizontal = 16.dp, vertical = 4.dp),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            filters.forEach { (id, label) ->
                                val selected = osFilter == id
                                Surface(
                                    onClick = { osFilter = id },
                                    shape = CircleShape,
                                    color = if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceContainerHigh,
                                ) {
                                    Text(
                                        label,
                                        color = if (selected) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant,
                                        style = MaterialTheme.typography.labelMedium,
                                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                        maxLines = 1,
                                        softWrap = false,
                                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 7.dp),
                                    )
                                }
                            }
                        }
                    }
                    item {
                        OutlinedTextField(
                            value = deviceQuery,
                            onValueChange = { deviceQuery = it },
                            singleLine = true,
                            leadingIcon = { Icon(Icons.Outlined.Search, null, Modifier.size(18.dp)) },
                            placeholder = { Text(stringResource(R.string.device_search), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            shape = RoundedCornerShape(18.dp),
                            colors = OutlinedTextFieldDefaults.colors(
                                unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                focusedContainerColor = MaterialTheme.colorScheme.surfaceContainer,
                                unfocusedBorderColor = Color.Transparent,
                                focusedBorderColor = MaterialTheme.colorScheme.primary.copy(alpha = 0.55f),
                            ),
                            modifier = Modifier
                                .widthIn(max = ContentMaxWidth)
                                .fillMaxWidth()
                                .padding(horizontal = 16.dp, vertical = 6.dp),
                        )
                    }
                }
            }

            if (showSshSection && discoveredSsh.isNotEmpty()) {
                item {
                    SettingsGroupCard(modifier = Modifier.widthIn(max = devicesMaxWidth).padding(top = 4.dp, bottom = 6.dp)) {
                        discoveredSsh.forEachIndexed { idx, peer ->
                            if (idx > 0) {
                                HorizontalDivider(
                                    Modifier.padding(start = 52.dp, end = 16.dp),
                                    thickness = 0.5.dp,
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
                                )
                            }
                            val saved = app.ssh.hosts.firstOrNull { it.host.equals(peer.host, ignoreCase = true) && it.port == peer.port }
                            val (netLabel, netBg, netFg) = sshNetColors(peer.network, isDark)
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .clickable {
                                        if (saved != null) {
                                            app.ssh.openTab(saved)
                                        } else {
                                            val low = peer.hostname.lowercase()
                                            val u = when {
                                                low.contains("azure") -> "azureuser"
                                                low.contains("ubuntu") -> "ubuntu"
                                                low.contains("debian") -> "debian"
                                                else -> "root"
                                            }
                                            if (peer.tailscaleSsh) {
                                                val sHost = app.ssh.saveHost(
                                                    SshHostProfile(
                                                        name = peer.hostname.ifBlank { peer.host },
                                                        host = peer.host,
                                                        port = peer.port,
                                                        username = u,
                                                        authType = "none",
                                                    ),
                                                )
                                                app.ssh.openTab(sHost)
                                            } else {
                                                editingSshHost = SshHostProfile(
                                                    name = peer.hostname.ifBlank { peer.host },
                                                    host = peer.host,
                                                    port = peer.port,
                                                    username = u,
                                                    authType = if (peer.network == "tailscale") "none" else "password",
                                                )
                                                sshEditorOpen = true
                                            }
                                        }
                                    }
                                    .padding(horizontal = 16.dp, vertical = 11.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Box(
                                    Modifier
                                        .size(9.dp)
                                        .clip(CircleShape)
                                        .background(if (peer.sshOpen) Color(0xFF22C55E) else MaterialTheme.colorScheme.outline),
                                )
                                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                        Text(
                                            saved?.name ?: peer.hostname,
                                            style = MaterialTheme.typography.bodyMedium,
                                            fontWeight = FontWeight.SemiBold,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.weight(1f, fill = false),
                                        )
                                        Surface(color = netBg, shape = CircleShape) {
                                            Text(
                                                if (peer.tailscaleSsh) "TS 免密" else netLabel,
                                                color = netFg,
                                                fontSize = 9.5.sp,
                                                fontWeight = FontWeight.SemiBold,
                                                maxLines = 1,
                                                softWrap = false,
                                                modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                                            )
                                        }
                                        peer.rttMs?.let {
                                            Text("${it}ms", fontFamily = Mono, fontSize = 10.sp, maxLines = 1, softWrap = false, color = if (isDark) Color(0xFF4ADE80) else Color(0xFF15803D))
                                        }
                                    }
                                    Text(
                                        "${peer.host}:${peer.port}" + (peer.banner?.let { " · $it" } ?: ""),
                                        fontFamily = Mono,
                                        fontSize = 11.sp,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                Text(
                                    if (saved != null) "直连" else if (peer.tailscaleSsh) "免密连" else "连接",
                                    color = MaterialTheme.colorScheme.primary,
                                    style = MaterialTheme.typography.labelMedium,
                                    fontWeight = FontWeight.SemiBold,
                                )
                            }
                        }
                    }
                }
            }

            // 统一合并 Airhand 设备与 SSH 主机到「自定义分组 / 未分类」（去掉“我的设备”与“SSH / Linux”冗余标题）
            val qTrim = deviceQuery.trim()
            val filteredSsh = if (showSshSection) {
                app.ssh.hosts.filter { h ->
                    qTrim.isEmpty() ||
                        h.name.contains(qTrim, ignoreCase = true) ||
                        h.host.contains(qTrim, ignoreCase = true) ||
                        h.username.contains(qTrim, ignoreCase = true) ||
                        (h.group?.contains(qTrim, ignoreCase = true) == true)
                }
            } else {
                emptyList()
            }

            if (totalCount == 0) {
                item { EmptyDevices() }
            } else if (filteredDevices.isEmpty() && filteredSsh.isEmpty()) {
                item {
                    SettingsGroupCard(modifier = Modifier.widthIn(max = devicesMaxWidth)) {
                        Text(
                            stringResource(R.string.device_no_match),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 18.dp, vertical = 16.dp),
                        )
                    }
                }
            } else {
                val groupedDevs = LinkedHashMap<String, MutableList<SavedDevice>>()
                val groupedSsh = LinkedHashMap<String, MutableList<SshHostProfile>>()
                filteredDevices.forEach { d ->
                    groupedDevs.getOrPut(d.group?.trim().orEmpty()) { ArrayList() }.add(d)
                }
                filteredSsh.forEach { h ->
                    groupedSsh.getOrPut(h.group?.trim().orEmpty()) { ArrayList() }.add(h)
                }
                val groupKeys = (groupedDevs.keys + groupedSsh.keys)
                    .distinct()
                    .sortedWith(compareBy<String> { it.isEmpty() }.thenBy { it.lowercase() })

                groupKeys.forEach { gKey ->
                    val dList = groupedDevs[gKey].orEmpty()
                    val sList = groupedSsh[gKey].orEmpty()
                    val count = dList.size + sList.size
                    val colKey = gKey.ifEmpty { "__ungrouped__" }
                    val collapsed = deviceQuery.isBlank() && collapsedDeviceGroups[colKey] == true
                    item(key = "unified-grp-hdr-$colKey") {
                        Row(
                            modifier = Modifier
                                .widthIn(max = devicesMaxWidth)
                                .fillMaxWidth()
                                .clickable(enabled = deviceQuery.isBlank()) { toggleDeviceGroup(colKey) }
                                .padding(start = 18.dp, end = 12.dp, top = 10.dp, bottom = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Icon(
                                    if (collapsed) Icons.Outlined.KeyboardArrowRight else Icons.Outlined.KeyboardArrowDown,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.size(18.dp),
                                )
                                Text(
                                    gKey.ifEmpty { stringResource(R.string.device_ungrouped) },
                                    style = MaterialTheme.typography.labelLarge,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                                Surface(
                                    shape = CircleShape,
                                    color = MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.7f),
                                ) {
                                    Text(
                                        count.toString(),
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSecondaryContainer,
                                        modifier = Modifier.padding(horizontal = 6.dp, vertical = 1.dp),
                                    )
                                }
                            }
                            if (gKey.isNotEmpty()) {
                                IconButton(
                                    onClick = { renamingDeviceGroup = gKey },
                                    modifier = Modifier.size(30.dp),
                                ) {
                                    Icon(
                                        Icons.Outlined.Edit,
                                        contentDescription = stringResource(R.string.device_edit_group),
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.size(15.dp),
                                    )
                                }
                            }
                        }
                    }
                    if (!collapsed) {
                        if (useGridMode && dList.isNotEmpty()) {
                            val singlePhoneHero = dList.size == 1 && screenWidthDp < 600
                            val effectiveCols = when {
                                singlePhoneHero -> 1
                                dList.size < gridCols -> dList.size.coerceAtLeast(if (gridCols >= 5) 3 else 2)
                                else -> gridCols
                            }
                            val gridRows = dList.chunked(effectiveCols)
                            gridRows.forEachIndexed { rowIdx, rowItems ->
                                item(key = "dev-grid-$colKey-$rowIdx-${rowItems.first().code}") {
                                    Row(
                                        modifier = Modifier
                                            .widthIn(max = devicesMaxWidth)
                                            .fillMaxWidth()
                                            .padding(horizontal = 16.dp, vertical = 5.dp),
                                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                                    ) {
                                        rowItems.forEach { d ->
                                            val liveSess = sessions.firstOrNull {
                                                it.phase.value == RemoteSession.Phase.Live &&
                                                    (it.code == d.code || (!d.hostKey.isNullOrBlank() && it.hostKey.equals(d.hostKey, ignoreCase = true)))
                                            }
                                            val preview = previewEntries[app.devicePreviews.keyOf(d)]
                                            val canRefresh = !d.hostKey.isNullOrBlank() || (accountState.enabled && accountState.loggedIn)
                                            DevicePreviewCard(
                                                d = d,
                                                modifier = Modifier.weight(1f),
                                                wideHero = singlePhoneHero,
                                                preview = preview,
                                                liveSession = liveSess,
                                                showScreenshot = settings.devicePreview,
                                                canRefreshPreview = canRefresh,
                                                connecting = busyCode == d.code,
                                                waiting = waitingCode == d.code,
                                                error = if (errorCode == d.code && code != d.code) error else null,
                                                onRefreshPreview = { app.devicePreviews.scheduleOne(d, force = true) },
                                                onClick = {
                                                    if (waitingCode == d.code || busyCode == d.code) return@DevicePreviewCard
                                                    connect(d.code, monitorMode = false, viewOnly = false)
                                                },
                                                onViewOnly = {
                                                    if (waitingCode == d.code || busyCode == d.code) return@DevicePreviewCard
                                                    connect(d.code, monitorMode = false, viewOnly = true)
                                                },
                                                onMonitor = if (OsKind.of(d.hostOs).let { it != OsKind.ANDROID && it != OsKind.IOS }) {
                                                    {
                                                        if (waitingCode == d.code || busyCode == d.code) return@DevicePreviewCard
                                                        connect(d.code, monitorMode = true)
                                                    }
                                                } else {
                                                    null
                                                },
                                                onCancel = { app.endSession() },
                                                onRename = { renaming = d },
                                                onGroup = { groupingDevice = d },
                                                onUnlock = if (OsKind.of(d.hostOs) in setOf(OsKind.WINDOWS, OsKind.MAC)) ({ unlocking = d }) else null,
                                                onExplorer = if (OsKind.of(d.hostOs).let { it != OsKind.ANDROID && it != OsKind.IOS }) {
                                                    { explorerDevice = d }
                                                } else {
                                                    null
                                                },
                                                onTerminal = if (OsKind.of(d.hostOs).let { it != OsKind.ANDROID && it != OsKind.IOS }) {
                                                    { terminalDevice = d to null }
                                                } else {
                                                    null
                                                },
                                                onPower = if (PowerEligibility.supportsHost(OsKind.of(d.hostOs))) {
                                                    { action ->
                                                        if (action == "lock") {
                                                            executeDevicePower(d, action)
                                                        } else {
                                                            confirmingPower = d to action
                                                        }
                                                    }
                                                } else {
                                                    null
                                                },
                                                onCopy = {
                                                    app.clipboard.write(Code.format(d.code))
                                                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.copied)) }
                                                },
                                                onShareQr = { sharingDevice = d },
                                                onDelete = { deleting = d },
                                            )
                                        }
                                        repeat(effectiveCols - rowItems.size) {
                                            Spacer(Modifier.weight(1f))
                                        }
                                    }
                                }
                            }
                        }
                        val rowDevices = if (useGridMode) emptyList() else dList
                        if (rowDevices.isNotEmpty() || sList.isNotEmpty()) {
                            item(key = "unified-grp-body-$colKey") {
                                SettingsGroupCard(modifier = Modifier.widthIn(max = devicesMaxWidth)) {
                                    var rendered = 0
                                    rowDevices.forEach { d ->
                                        if (rendered > 0) {
                                            HorizontalDivider(
                                                Modifier.padding(start = 66.dp, end = 16.dp),
                                                thickness = 0.5.dp,
                                                color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
                                            )
                                        }
                                        rendered++
                                        val liveSess = sessions.firstOrNull {
                                            it.phase.value == RemoteSession.Phase.Live &&
                                                (it.code == d.code || (!d.hostKey.isNullOrBlank() && it.hostKey.equals(d.hostKey, ignoreCase = true)))
                                        }
                                        val preview = previewEntries[app.devicePreviews.keyOf(d)]
                                        val rowStatus = when {
                                            liveSess != null -> DevicePreviewManager.Status.ONLINE
                                            else -> preview?.status ?: DevicePreviewManager.Status.IDLE
                                        }
                                        val rowBadge = when {
                                            liveSess != null -> stringResource(R.string.session_active)
                                            rowStatus == DevicePreviewManager.Status.ONLINE -> stringResource(R.string.device_status_online)
                                            rowStatus == DevicePreviewManager.Status.LOCKED -> stringResource(R.string.device_status_locked)
                                            rowStatus == DevicePreviewManager.Status.OFFLINE -> stringResource(R.string.device_status_offline)
                                            else -> null
                                        }
                                        val rowBadgeColor = when {
                                            liveSess != null || rowStatus == DevicePreviewManager.Status.ONLINE -> Brand.good
                                            rowStatus == DevicePreviewManager.Status.LOCKED -> Brand.warn
                                            else -> MaterialTheme.colorScheme.outline
                                        }
                                        DeviceRow(
                                            d = d,
                                            statusBadge = rowBadge,
                                            statusColor = rowBadgeColor,
                                            connecting = busyCode == d.code,
                                            waiting = waitingCode == d.code,
                                            error = if (errorCode == d.code && code != d.code) error else null,
                                            onClick = {
                                                if (waitingCode == d.code || busyCode == d.code) return@DeviceRow
                                                connect(d.code, monitorMode = false, viewOnly = false)
                                            },
                                            onViewOnly = {
                                                if (waitingCode == d.code || busyCode == d.code) return@DeviceRow
                                                connect(d.code, monitorMode = false, viewOnly = true)
                                            },
                                            onMonitor = if (OsKind.of(d.hostOs).let { it != OsKind.ANDROID && it != OsKind.IOS }) {
                                                {
                                                    if (waitingCode == d.code || busyCode == d.code) return@DeviceRow
                                                    connect(d.code, monitorMode = true)
                                                }
                                            } else {
                                                null
                                            },
                                            onCancel = { app.endSession() },
                                            onRename = { renaming = d },
                                            onGroup = { groupingDevice = d },
                                            onUnlock = if (OsKind.of(d.hostOs) in setOf(OsKind.WINDOWS, OsKind.MAC)) ({ unlocking = d }) else null,
                                            onExplorer = if (OsKind.of(d.hostOs).let { it != OsKind.ANDROID && it != OsKind.IOS }) {
                                                { explorerDevice = d }
                                            } else {
                                                null
                                            },
                                            onTerminal = if (OsKind.of(d.hostOs).let { it != OsKind.ANDROID && it != OsKind.IOS }) {
                                                { terminalDevice = d to null }
                                            } else {
                                                null
                                            },
                                            onPower = if (PowerEligibility.supportsHost(OsKind.of(d.hostOs))) {
                                                { action ->
                                                    if (action == "lock") {
                                                        executeDevicePower(d, action)
                                                    } else {
                                                        confirmingPower = d to action
                                                    }
                                                }
                                            } else {
                                                null
                                            },
                                            onCopy = {
                                                app.clipboard.write(Code.format(d.code))
                                                scope.launch { snackbar.showSnackbar(ctx.getString(R.string.copied)) }
                                            },
                                            onShareQr = { sharingDevice = d },
                                            onDelete = { deleting = d },
                                        )
                                    }
                                    sList.forEach { h ->
                                        if (rendered > 0) {
                                            HorizontalDivider(
                                                Modifier.padding(start = 66.dp, end = 16.dp),
                                                thickness = 0.5.dp,
                                                color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
                                            )
                                        }
                                        rendered++
                                        val (netLabel, netBg, netFg) = sshNetColors(classifySshNetwork(h.host), isDark)
                                        val activeCount = app.ssh.tabs.count { it.profile.id == h.id }
                                        var sshMenu by remember(h.id) { mutableStateOf(false) }
                                        Row(
                                            Modifier
                                                .fillMaxWidth()
                                                .clickable { app.ssh.openTab(h) }
                                                .padding(start = 16.dp, end = 6.dp, top = 11.dp, bottom = 11.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                                        ) {
                                            Surface(
                                                shape = RoundedCornerShape(12.dp),
                                                color = netBg,
                                                modifier = Modifier.size(38.dp),
                                            ) {
                                                Box(contentAlignment = Alignment.Center) {
                                                    Icon(Icons.Outlined.Terminal, null, tint = netFg, modifier = Modifier.size(20.dp))
                                                }
                                            }
                                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                                                Row(
                                                    Modifier.fillMaxWidth(),
                                                    verticalAlignment = Alignment.CenterVertically,
                                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                                ) {
                                                    Text(
                                                        h.name,
                                                        style = MaterialTheme.typography.bodyLarge,
                                                        fontWeight = FontWeight.Medium,
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                        modifier = Modifier.weight(1f, fill = false),
                                                    )
                                                    Surface(color = netBg, shape = CircleShape) {
                                                        Text(
                                                            netLabel,
                                                            color = netFg,
                                                            fontSize = 9.5.sp,
                                                            fontWeight = FontWeight.SemiBold,
                                                            maxLines = 1,
                                                            softWrap = false,
                                                            modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                                                        )
                                                    }
                                                    if (activeCount > 0) {
                                                        Surface(color = if (isDark) Color(0xFF14532D) else Color(0xFFDCFCE7), shape = CircleShape) {
                                                            Text(
                                                                "运行中($activeCount)",
                                                                color = if (isDark) Color(0xFF86EFAC) else Color(0xFF15803D),
                                                                fontSize = 9.5.sp,
                                                                fontWeight = FontWeight.SemiBold,
                                                                maxLines = 1,
                                                                softWrap = false,
                                                                modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                                                            )
                                                        }
                                                    }
                                                }
                                                Text(
                                                    "${h.username}@${h.host}:${h.port}" + (h.jump?.let { " ⇢ via ${it.host}" } ?: ""),
                                                    fontFamily = Mono,
                                                    fontSize = 11.5.sp,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            }
                                            Box {
                                                IconButton(onClick = { sshMenu = true }, modifier = Modifier.size(36.dp)) {
                                                    Icon(Icons.Outlined.MoreVert, null, tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(19.dp))
                                                }
                                                DropdownMenu(expanded = sshMenu, onDismissRequest = { sshMenu = false }) {
                                                    DropdownMenuItem(
                                                        text = { Text(if (h.group.isNullOrBlank()) "设置分组" else "分组：${h.group}") },
                                                        leadingIcon = { Icon(Icons.Outlined.FolderOpen, null) },
                                                        onClick = { sshMenu = false; groupingSshHost = h },
                                                    )
                                                    DropdownMenuItem(
                                                        text = { Text("编辑主机") },
                                                        leadingIcon = { Icon(Icons.Outlined.Edit, null) },
                                                        onClick = {
                                                            sshMenu = false
                                                            editingSshHost = h
                                                            sshEditorOpen = true
                                                        },
                                                    )
                                                    DropdownMenuItem(
                                                        text = { Text("重启主机") },
                                                        leadingIcon = { Icon(Icons.Outlined.Refresh, null) },
                                                        onClick = { sshMenu = false; pendingSshPower = h to "reboot" },
                                                    )
                                                    DropdownMenuItem(
                                                        text = { Text("关机主机", color = MaterialTheme.colorScheme.error) },
                                                        leadingIcon = { Icon(Icons.Outlined.PowerSettingsNew, null, tint = MaterialTheme.colorScheme.error) },
                                                        onClick = { sshMenu = false; pendingSshPower = h to "poweroff" },
                                                    )
                                                    DropdownMenuItem(
                                                        text = { Text(stringResource(R.string.delete)) },
                                                        leadingIcon = { Icon(Icons.Outlined.DeleteOutline, null) },
                                                        onClick = { sshMenu = false; app.ssh.deleteHost(h.id) },
                                                    )
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    val allExistingGroups = remember(devices, app.ssh.hosts.size) {
        (devices.mapNotNull { it.group?.trim()?.takeIf { g -> g.isNotEmpty() } } +
            app.ssh.hosts.mapNotNull { it.group?.trim()?.takeIf { g -> g.isNotEmpty() } })
            .distinct()
            .sorted()
    }

    pendingSshPower?.let { (host, action) ->
        AlertDialog(
            onDismissRequest = { pendingSshPower = null },
            title = { Text("确认${if (action == "reboot") "重启" else "关机"}远程主机") },
            text = { Text("主机：${host.name}（${host.username}@${host.host}:${host.port}）\n\n将使用此主机已保存的 SSH 凭据并完成主机密钥校验，然后发送远程${if (action == "reboot") "重启" else "关机"}请求。") },
            confirmButton = { TextButton(onClick = { pendingSshPower = null; app.ssh.requestPower(host, action) { sshPowerResult = it } }) { Text("确认${if (action == "reboot") "重启" else "关机"}") } },
            dismissButton = { TextButton(onClick = { pendingSshPower = null }) { Text("取消") } },
        )
    }
    sshPowerResult?.let { result ->
        AlertDialog(onDismissRequest = { sshPowerResult = null }, title = { Text("远程操作结果") }, text = { Text(result) }, confirmButton = { TextButton(onClick = { sshPowerResult = null }) { Text("知道了") } })
    }

    // 设置设备分组对话框（含已有分组快捷选择）
    groupingDevice?.let { d ->
        var input by remember(d.code) { mutableStateOf(d.group.orEmpty()) }
        AlertDialog(
            onDismissRequest = { groupingDevice = null },
            title = { Text("设置分组 · ${d.title().ifBlank { Code.format(d.code) }}") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    OutlinedTextField(
                        value = input,
                        onValueChange = { input = it },
                        singleLine = true,
                        label = { Text("分组名称") },
                        placeholder = { Text("如 公司 / 家里 / 路由器，留空为未分类") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (allExistingGroups.isNotEmpty()) {
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            allExistingGroups.forEach { g ->
                                FilterChip(
                                    selected = input.trim() == g,
                                    onClick = { input = g },
                                    label = { Text(g, fontSize = 12.sp) },
                                )
                            }
                        }
                    }
                }
            },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (!d.group.isNullOrBlank()) {
                        TextButton(
                            onClick = {
                                app.devices.setGroup(d.code, null)
                                groupingDevice = null
                            },
                        ) { Text("移出分组") }
                    }
                    Button(
                        onClick = {
                            app.devices.setGroup(d.code, input.trim().ifEmpty { null })
                            groupingDevice = null
                        },
                    ) { Text(stringResource(R.string.save)) }
                }
            },
            dismissButton = { TextButton(onClick = { groupingDevice = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }

    // 设置 SSH 主机分组对话框
    groupingSshHost?.let { h ->
        var input by remember(h.id) { mutableStateOf(h.group.orEmpty()) }
        AlertDialog(
            onDismissRequest = { groupingSshHost = null },
            title = { Text("设置分组 · ${h.name}") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    OutlinedTextField(
                        value = input,
                        onValueChange = { input = it },
                        singleLine = true,
                        label = { Text("分组名称") },
                        placeholder = { Text("如 路由器 / 中转站 / AIAgent，留空为未分类") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (allExistingGroups.isNotEmpty()) {
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            allExistingGroups.forEach { g ->
                                FilterChip(
                                    selected = input.trim() == g,
                                    onClick = { input = g },
                                    label = { Text(g, fontSize = 12.sp) },
                                )
                            }
                        }
                    }
                }
            },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (!h.group.isNullOrBlank()) {
                        TextButton(
                            onClick = {
                                app.ssh.setHostGroup(h.id, null)
                                groupingSshHost = null
                            },
                        ) { Text("移出分组") }
                    }
                    Button(
                        onClick = {
                            app.ssh.setHostGroup(h.id, input.trim().ifEmpty { null })
                            groupingSshHost = null
                        },
                    ) { Text(stringResource(R.string.save)) }
                }
            },
            dismissButton = { TextButton(onClick = { groupingSshHost = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }

    // 重命名 / 解散分组对话框（同时作用于远程设备与 SSH 主机）
    renamingDeviceGroup?.let { oldGroup ->
        var input by remember(oldGroup) { mutableStateOf(oldGroup) }
        AlertDialog(
            onDismissRequest = { renamingDeviceGroup = null },
            title = { Text("编辑分组「$oldGroup」") },
            text = {
                OutlinedTextField(
                    value = input,
                    onValueChange = { input = it },
                    singleLine = true,
                    label = { Text("新的分组名称") },
                    placeholder = { Text("留空则解散分组") },
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    TextButton(
                        onClick = {
                            app.devices.renameGroup(oldGroup, null)
                            app.ssh.renameHostGroup(oldGroup, null)
                            renamingDeviceGroup = null
                        },
                    ) { Text("解散分组") }
                    Button(
                        onClick = {
                            val dst = input.trim().ifEmpty { null }
                            app.devices.renameGroup(oldGroup, dst)
                            app.ssh.renameHostGroup(oldGroup, dst)
                            renamingDeviceGroup = null
                        },
                    ) { Text(stringResource(R.string.save)) }
                }
            },
            dismissButton = { TextButton(onClick = { renamingDeviceGroup = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }

    if (sshEditorOpen) {
        SshHostEditorDialog(
            initial = editingSshHost,
            existingGroups = allExistingGroups,
            onDismiss = { sshEditorOpen = false },
            onSave = { profile, connectNow ->
                val saved = app.ssh.saveHost(profile)
                sshEditorOpen = false
                if (connectNow) app.ssh.openTab(saved)
            },
        )
    }

    // 对方要配对码、或者对方的身份变了（用户确认是重装了之后重新配对）：输入对方托盘菜单里的配对码再连
    askUser?.let { prompt ->
        val hint = stringResource(R.string.pairing_hint)
        EditTextDialog(
            title = stringResource(R.string.pairing_title),
            initial = "",
            label = stringResource(R.string.pairing_label),
            supporting = Messages.problem(ctx, prompt.problem),
            placeholder = "000000",
            keyboardType = KeyboardType.Number,
            validate = { if (it.count(Char::isDigit) == 6) null else hint },
            onDismiss = { askUser = null },
            onSave = {
                askUser = null
                error = null
                errorCode = null
                val pin = it.filter(Char::isDigit)
                if (prompt.directAddr != null) {
                    app.startDirectSession(
                        addr = prompt.directAddr,
                        viewOnly = prompt.viewOnly,
                        hostKey = prompt.hostKey,
                        pairing = pin,
                        monitorMode = prompt.monitorMode,
                        initialExtend = if (prompt.monitorMode) nativeMonitorSpec(null) else null,
                    )
                } else {
                    val knownOs = devices.firstOrNull { d -> d.code == prompt.target }?.hostOs?.let(OsKind::of)
                    app.startSession(
                        prompt.target,
                        viewOnly = prompt.viewOnly,
                        pairing = pin,
                        monitorMode = prompt.monitorMode,
                        initialExtend = if (prompt.monitorMode) nativeMonitorSpec(knownOs) else null,
                    )
                }
            },
        )
    }
    renaming?.let { d ->
        EditTextDialog(
            title = stringResource(R.string.device_rename),
            initial = d.title(),
            placeholder = d.hostName.ifBlank { Code.format(d.code) },
            onDismiss = { renaming = null },
            onSave = {
                app.devices.rename(d.code, it.takeIf { n -> n != d.hostName })
                renaming = null
            },
        )
    }
    unlocking?.let { d ->
        val hasCred = remember(vaultRev, d.code, d.hostKey) { app.unlockVault.hasCredential(d.code, d.hostKey) }
        DesktopUnlockDialog(
            code = d.code,
            mac = OsKind.of(d.hostOs) == OsKind.MAC,
            deviceTitle = d.title().ifBlank { Code.format(d.code) },
            hostKey = d.hostKey,
            initialAutoUnlock = d.autoUnlock,
            initialAutoSubmit = d.unlockAutoSubmit,
            initialMethod = d.unlockMethod,
            hasSavedCredential = hasCred,
            onDismiss = { unlocking = null },
            onSaved = { _, _ ->
                scope.launch { snackbar.showSnackbar(ctx.getString(R.string.win_unlock_saved)) }
            },
        )
    }
    deleting?.let { d ->
        ConfirmDialog(
            title = stringResource(R.string.device_delete_title),
            text = stringResource(R.string.device_delete_text, d.title().ifBlank { Code.format(d.code) }),
            confirm = stringResource(R.string.delete),
            destructive = true,
            onDismiss = { deleting = null },
            onConfirm = {
                deleting = null
                val removed = d
                app.devices.delete(d.code)
                scope.launch {
                    val r = snackbar.showSnackbar(ctx.getString(R.string.device_deleted), ctx.getString(R.string.undo), withDismissAction = true)
                    if (r == SnackbarResult.ActionPerformed) app.devices.restore(removed)
                }
            },
        )
    }
    if (serverDetails) {
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { serverDetails = false },
            title = { Text(stringResource(R.string.server)) },
            text = {
                Column {
                    Text(app.settings.value.server, style = MaterialTheme.typography.bodyLarge)
                    Spacer(Modifier.height(8.dp))
                    Text(Messages.server(ctx, server), color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            },
            confirmButton = { TextButton(onClick = { serverDetails = false }) { Text(stringResource(R.string.close)) } },
            dismissButton = {
                TextButton(onClick = {
                    serverDetails = false
                    onOpenSettings()
                }) { Text(stringResource(R.string.open_settings)) }
            },
        )
    }
    if (importQrOpen && !BuildConfig.LOCK_SERVERS && BuildConfig.AUTH_URL.isBlank()) {
        QrImportDialog(
            title = stringResource(R.string.qr_import_title),
            hint = stringResource(
                if (BuildConfig.LOCK_SERVERS) R.string.qr_import_hint_private else R.string.qr_import_hint,
            ),
            placeholder = "airhand://device?code=...",
            onImport = { raw ->
                val inv = QrInvite.parse(raw) ?: return@QrImportDialog ctx.getString(R.string.qr_invalid)
                if (inv is AirhandInvite.Device) code = inv.code
                onScannedInvite(inv)
            },
            onDismiss = { importQrOpen = false },
        )
    }
    explorerDevice?.let { d ->
        RemoteExplorerDialog(
            device = d,
            onDismiss = { explorerDevice = null },
            onOpenTerminal = { cwd ->
                explorerDevice = null
                terminalDevice = d to cwd.ifBlank { null }
            },
        )
    }

    terminalDevice?.let { (d, cwd) ->
        RemoteTerminalDialog(
            device = d,
            initialCwd = cwd,
            onDismiss = { terminalDevice = null },
        )
    }

    confirmingPower?.let { (d, action) ->
        val label = devicePowerLabel(action)
        val targetName = d.title().ifBlank { Code.format(d.code) }
        ConfirmDialog(
            title = stringResource(R.string.power_confirm_title, label),
            text = stringResource(R.string.power_confirm_body, label, targetName),
            confirm = label,
            destructive = true,
            onDismiss = { confirmingPower = null },
            onConfirm = {
                confirmingPower = null
                executeDevicePower(d, action)
            },
        )
    }

    sharingDevice?.let { d ->
        val cfg = app.settings.value
        val locked = BuildConfig.LOCK_SERVERS
        val uri = remember(d.code, d.alias, d.hostName, cfg.server, cfg.fingerprint, locked) {
            QrInvite.formatDevice(
                code = d.code,
                name = d.title().ifBlank { null },
                server = if (locked) null else cfg.server.takeIf { it.isNotBlank() },
                fp = if (locked) null else cfg.fingerprint.ifBlank { cfg.learnedFp.orEmpty() }.takeIf { it.isNotBlank() },
            )
        }
        QrShareDialog(
            title = stringResource(R.string.qr_device_title, d.title().ifBlank { Code.format(d.code) }),
            subtitle = stringResource(R.string.qr_device_subtitle),
            uri = uri,
            onDismiss = { sharingDevice = null },
        )
    }
}

@Composable
private fun ActiveSessionCard(name: String, os: String, monitorMode: Boolean, session: RemoteSession, onOpen: () -> Unit, onDisconnect: () -> Unit) {
    Card(
        onClick = onOpen,
        modifier = Modifier
            .widthIn(max = ContentMaxWidth)
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 4.dp),
        shape = RoundedCornerShape(22.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.primaryContainer),
    ) {
        Row(Modifier.padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            DeviceArtworkPlate(
                os = os,
                name = name,
                live = true,
                modifier = Modifier.width(60.dp).height(40.dp),
                cornerRadius = 8.dp,
                contentPadding = 3.dp,
            )
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(name, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val stats by session.stats.collectAsState()
                val status = stringResource(if (monitorMode) R.string.monitor_active else R.string.session_active)
                val link = stats?.takeIf { it.width > 0 }?.let { stringResource(pathLabelRes(it)) }
                val latency = stats?.rttMs?.let { stringResource(R.string.latency_ms, it.roundToInt()) }
                Text(listOfNotNull(status, link, latency).joinToString(" · "), style = MaterialTheme.typography.bodySmall)
            }
            TextButton(onClick = onDisconnect) { Text(stringResource(R.string.disconnect)) }
        }
    }
}

@Composable
private fun ServerProblemCard(text: String, onOpenSettings: (() -> Unit)?) {
    Card(
        Modifier
            .widthIn(max = ContentMaxWidth)
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 4.dp),
        shape = RoundedCornerShape(22.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer),
    ) {
        Row(Modifier.padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(
                text,
                color = MaterialTheme.colorScheme.onErrorContainer,
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.weight(1f),
            )
            if (onOpenSettings != null) {
                TextButton(onClick = onOpenSettings) { Text(stringResource(R.string.open_settings)) }
            }
        }
    }
}

@Composable
private fun EmptyDevices() {
    Surface(
        modifier = Modifier
            .widthIn(max = ContentMaxWidth)
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 4.dp),
        shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        border = cardBorder(alpha = 0.6f),
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = 28.dp, vertical = 28.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(
                Icons.Outlined.DevicesOther,
                null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.55f),
                modifier = Modifier.size(40.dp),
            )
            Spacer(Modifier.height(12.dp))
            Text(
                stringResource(R.string.my_devices_empty),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun DevicePreviewCard(
    d: SavedDevice,
    modifier: Modifier = Modifier,
    wideHero: Boolean = false,
    preview: DevicePreviewManager.Entry?,
    liveSession: RemoteSession?,
    showScreenshot: Boolean,
    canRefreshPreview: Boolean,
    connecting: Boolean,
    waiting: Boolean,
    error: String?,
    onRefreshPreview: () -> Unit,
    onClick: () -> Unit,
    onViewOnly: () -> Unit,
    onMonitor: (() -> Unit)?,
    onCancel: () -> Unit,
    onRename: () -> Unit,
    onGroup: () -> Unit,
    onUnlock: (() -> Unit)?,
    onExplorer: (() -> Unit)?,
    onTerminal: (() -> Unit)?,
    onPower: ((String) -> Unit)?,
    onCopy: () -> Unit,
    onShareQr: () -> Unit,
    onDelete: () -> Unit,
) {
    val isDark = LocalAirhandDark.current
    val hostLocked = liveSession?.hostLocked?.collectAsState()?.value == true
    val status = when {
        liveSession != null && hostLocked -> DevicePreviewManager.Status.LOCKED
        liveSession != null -> DevicePreviewManager.Status.ONLINE
        else -> preview?.status ?: DevicePreviewManager.Status.IDLE
    }
    val bmp = if (showScreenshot) preview?.bitmap else null
    val accent = osAccent(d.hostOs, MaterialTheme.colorScheme.primary)
    val pillColor = when {
        liveSession != null || status == DevicePreviewManager.Status.ONLINE -> Brand.good
        status == DevicePreviewManager.Status.LOCKED -> Brand.warn
        status == DevicePreviewManager.Status.PROBING -> MaterialTheme.colorScheme.primary
        else -> MaterialTheme.colorScheme.outline
    }
    val pillText = when {
        liveSession != null -> stringResource(R.string.session_active)
        status == DevicePreviewManager.Status.ONLINE -> stringResource(R.string.device_status_online)
        status == DevicePreviewManager.Status.LOCKED -> stringResource(R.string.device_status_locked)
        status == DevicePreviewManager.Status.PROBING -> stringResource(R.string.device_status_probing)
        status == DevicePreviewManager.Status.OFFLINE -> stringResource(R.string.device_status_offline)
        else -> null
    }
    var menu by remember { mutableStateOf(false) }

    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        border = when {
            liveSession != null -> androidx.compose.foundation.BorderStroke(1.dp, Brand.good.copy(alpha = 0.48f))
            status == DevicePreviewManager.Status.ONLINE -> androidx.compose.foundation.BorderStroke(1.dp, Brand.good.copy(alpha = 0.28f))
            else -> cardBorder(alpha = 0.5f)
        },
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .clickable(onClick = onClick)
                .padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Box(
                Modifier
                    .fillMaxWidth()
                    .aspectRatio(if (wideHero) 16f / 9f else 16f / 10f)
                    .clip(RoundedCornerShape(13.dp)),
            ) {
                if (bmp != null) {
                    Image(
                        bitmap = bmp.asImageBitmap(),
                        contentDescription = d.title(),
                        contentScale = ContentScale.Crop,
                        alpha = if (status == DevicePreviewManager.Status.OFFLINE) 0.45f else 1f,
                        modifier = Modifier.fillMaxSize(),
                    )
                } else {
                    DeviceArtworkPlate(
                        os = d.hostOs,
                        name = d.title(),
                        live = liveSession != null || status == DevicePreviewManager.Status.ONLINE,
                        modifier = Modifier.fillMaxSize(),
                        cornerRadius = 13.dp,
                        contentPadding = 8.dp,
                    )
                }
                if (pillText != null) {
                    Surface(
                        shape = CircleShape,
                        color = Color(0x990F172A),
                        modifier = Modifier
                            .align(Alignment.TopStart)
                            .padding(6.dp),
                    ) {
                        Row(
                            Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Box(
                                Modifier
                                    .size(5.5.dp)
                                    .clip(CircleShape)
                                    .background(pillColor),
                            )
                            Text(
                                pillText,
                                color = Color(0xFFF8FAFC),
                                style = MaterialTheme.typography.labelSmall,
                                fontSize = 10.sp,
                                fontWeight = FontWeight.SemiBold,
                            )
                        }
                    }
                }
                if (showScreenshot && canRefreshPreview) {
                    Surface(
                        onClick = onRefreshPreview,
                        shape = CircleShape,
                        color = Color(0x880F172A),
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .padding(6.dp)
                            .size(24.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            if (status == DevicePreviewManager.Status.PROBING) {
                                CircularProgressIndicator(
                                    color = Color.White,
                                    strokeWidth = 1.6.dp,
                                    modifier = Modifier.size(11.dp),
                                )
                            } else {
                                Icon(
                                    Icons.Outlined.Refresh,
                                    contentDescription = stringResource(R.string.device_refresh_previews),
                                    tint = Color(0xFFF8FAFC),
                                    modifier = Modifier.size(13.dp),
                                )
                            }
                        }
                    }
                }
            }
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 2.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Column(
                    Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Text(
                        d.title().ifBlank { Code.format(d.code) },
                        style = MaterialTheme.typography.titleSmall,
                        fontSize = 14.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    when {
                        waiting -> Text(
                            stringResource(R.string.device_waiting),
                            style = MaterialTheme.typography.labelSmall,
                            color = Brand.warnText(isDark),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        error != null -> Text(
                            error,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.error,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        else -> Text(
                            Code.format(d.code),
                            style = MaterialTheme.typography.bodySmall,
                            fontSize = 11.sp,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                if (connecting || waiting) {
                    TextButton(
                        onClick = onCancel,
                        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                    ) {
                        Text(stringResource(R.string.cancel), fontSize = 11.5.sp)
                    }
                } else {
                    Box {
                        IconButton(
                            onClick = { menu = true },
                            modifier = Modifier.size(30.dp),
                        ) {
                            Icon(
                                Icons.Outlined.MoreVert,
                                stringResource(R.string.more),
                                modifier = Modifier.size(17.dp),
                            )
                        }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.view_only_enter)) },
                                leadingIcon = { Icon(Icons.Outlined.Visibility, null) },
                                onClick = { menu = false; onViewOnly() },
                            )
                            if (onMonitor != null) {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.connect_second_monitor)) },
                                    leadingIcon = { Icon(Icons.Outlined.Monitor, null) },
                                    onClick = { menu = false; onMonitor() },
                                )
                            }
                            if (onExplorer != null) {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.explorer_title)) },
                                    leadingIcon = { Icon(Icons.Outlined.FolderOpen, null) },
                                    onClick = { menu = false; onExplorer() },
                                )
                            }
                            if (onTerminal != null) {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.terminal_title)) },
                                    leadingIcon = { Icon(Icons.Outlined.Terminal, null) },
                                    onClick = { menu = false; onTerminal() },
                                )
                            }
                            if (onPower != null) {
                                HorizontalDivider()
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.power_lock)) },
                                    leadingIcon = { Icon(Icons.Outlined.Lock, null) },
                                    onClick = { menu = false; onPower("lock") },
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.power_sleep)) },
                                    leadingIcon = { Icon(Icons.Outlined.Bedtime, null) },
                                    onClick = { menu = false; onPower("sleep") },
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.power_restart)) },
                                    leadingIcon = { Icon(Icons.Outlined.RestartAlt, null) },
                                    onClick = { menu = false; onPower("restart") },
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.power_shutdown), color = MaterialTheme.colorScheme.error) },
                                    leadingIcon = { Icon(Icons.Outlined.PowerSettingsNew, null, tint = MaterialTheme.colorScheme.error) },
                                    onClick = { menu = false; onPower("shutdown") },
                                )
                                HorizontalDivider()
                            }
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.device_rename)) },
                                leadingIcon = { Icon(Icons.Outlined.Edit, null) },
                                onClick = { menu = false; onRename() },
                            )
                            if (onUnlock != null) {
                                DropdownMenuItem(
                                    text = { Text(stringResource(if (OsKind.of(d.hostOs) == OsKind.MAC) R.string.mac_unlock_title else R.string.win_unlock_title)) },
                                    leadingIcon = { Icon(Icons.Outlined.LockOpen, null) },
                                    onClick = { menu = false; onUnlock() },
                                )
                            }
                            DropdownMenuItem(
                                text = { Text(if (d.group.isNullOrBlank()) "设置分组" else "分组：${d.group}") },
                                leadingIcon = { Icon(Icons.Outlined.FolderOpen, null) },
                                onClick = { menu = false; onGroup() },
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(if (':' in d.code) R.string.copy else R.string.copy_code)) },
                                leadingIcon = { Icon(Icons.Outlined.ContentCopy, null) },
                                onClick = { menu = false; onCopy() },
                            )
                            if (Code.parse(d.code) != null) {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.qr_share_device)) },
                                    leadingIcon = { Icon(Icons.Outlined.QrCode2, null) },
                                    onClick = { menu = false; onShareQr() },
                                )
                            }
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.delete)) },
                                leadingIcon = { Icon(Icons.Outlined.DeleteOutline, null) },
                                onClick = { menu = false; onDelete() },
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun DeviceRow(
    d: SavedDevice,
    modifier: Modifier = Modifier,
    statusBadge: String? = null,
    statusColor: Color = MaterialTheme.colorScheme.outline,
    connecting: Boolean,
    waiting: Boolean,
    error: String?,
    onClick: () -> Unit,
    onViewOnly: () -> Unit,
    onMonitor: (() -> Unit)?,
    onCancel: () -> Unit,
    onRename: () -> Unit,
    onGroup: () -> Unit,
    onUnlock: (() -> Unit)?,
    onExplorer: (() -> Unit)?,
    onTerminal: (() -> Unit)?,
    onPower: ((String) -> Unit)?,
    onCopy: () -> Unit,
    onShareQr: () -> Unit,
    onDelete: () -> Unit,
) {
    val ctx = LocalContext.current
    var menu by remember { mutableStateOf(false) }
    Row(
        modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(start = 16.dp, top = 11.dp, bottom = 11.dp, end = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        DeviceArtworkPlate(
            os = d.hostOs,
            name = d.title(),
            live = statusColor == Brand.good,
            modifier = Modifier.width(56.dp).height(38.dp),
            cornerRadius = 8.dp,
            contentPadding = 3.dp,
        )
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    d.title().ifBlank { Code.format(d.code) },
                    style = MaterialTheme.typography.bodyLarge,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (statusBadge != null) {
                    Surface(
                        shape = CircleShape,
                        color = statusColor.copy(alpha = 0.13f),
                    ) {
                        Text(
                            statusBadge,
                            color = statusColor,
                            style = MaterialTheme.typography.labelSmall,
                            fontSize = 10.sp,
                            maxLines = 1,
                            modifier = Modifier.padding(horizontal = 7.dp, vertical = 1.5.dp),
                        )
                    }
                }
            }
            val sub = listOf(Code.format(d.code), d.hostOs, Messages.ago(ctx, d.lastUsed)).filter { it.isNotBlank() }.joinToString(" · ")
            Text(
                sub,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            when {
                waiting -> Text(
                    stringResource(R.string.device_waiting),
                    style = MaterialTheme.typography.bodySmall,
                    color = Brand.warnText(MaterialTheme.colorScheme.background.red < 0.5f),
                )
                error != null -> Text(error, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
            }
        }
        when {
            connecting || waiting -> TextButton(onClick = onCancel) { Text(stringResource(R.string.cancel)) }
            else -> Row(verticalAlignment = Alignment.CenterVertically) {
                if (onMonitor != null) {
                    IconButton(onClick = onMonitor) {
                        Icon(
                            Icons.Outlined.Monitor,
                            stringResource(R.string.connect_second_monitor),
                            tint = MaterialTheme.colorScheme.primary,
                        )
                    }
                }
                Box {
                    IconButton(onClick = { menu = true }) { Icon(Icons.Outlined.MoreVert, stringResource(R.string.more)) }
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.view_only_enter)) },
                            leadingIcon = { Icon(Icons.Outlined.Visibility, null) },
                            onClick = { menu = false; onViewOnly() },
                        )
                        if (onExplorer != null) {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.explorer_title)) },
                                leadingIcon = { Icon(Icons.Outlined.FolderOpen, null) },
                                onClick = { menu = false; onExplorer() },
                            )
                        }
                        if (onTerminal != null) {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.terminal_title)) },
                                leadingIcon = { Icon(Icons.Outlined.Terminal, null) },
                                onClick = { menu = false; onTerminal() },
                            )
                        }
                        if (onPower != null) {
                            HorizontalDivider()
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.power_lock)) },
                                leadingIcon = { Icon(Icons.Outlined.Lock, null) },
                                onClick = { menu = false; onPower("lock") },
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.power_sleep)) },
                                leadingIcon = { Icon(Icons.Outlined.Bedtime, null) },
                                onClick = { menu = false; onPower("sleep") },
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.power_restart)) },
                                leadingIcon = { Icon(Icons.Outlined.RestartAlt, null) },
                                onClick = { menu = false; onPower("restart") },
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.power_shutdown), color = MaterialTheme.colorScheme.error) },
                                leadingIcon = { Icon(Icons.Outlined.PowerSettingsNew, null, tint = MaterialTheme.colorScheme.error) },
                                onClick = { menu = false; onPower("shutdown") },
                            )
                            HorizontalDivider()
                        }
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.device_rename)) },
                            leadingIcon = { Icon(Icons.Outlined.Edit, null) },
                            onClick = { menu = false; onRename() },
                        )
                        if (onUnlock != null) {
                            DropdownMenuItem(
                                text = { Text(stringResource(if (OsKind.of(d.hostOs) == OsKind.MAC) R.string.mac_unlock_title else R.string.win_unlock_title)) },
                                leadingIcon = { Icon(Icons.Outlined.LockOpen, null) },
                                onClick = { menu = false; onUnlock() },
                            )
                        }
                        DropdownMenuItem(
                            text = { Text(if (d.group.isNullOrBlank()) "设置分组" else "分组：${d.group}") },
                            leadingIcon = { Icon(Icons.Outlined.FolderOpen, null) },
                            onClick = { menu = false; onGroup() },
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(if (':' in d.code) R.string.copy else R.string.copy_code)) },
                            leadingIcon = { Icon(Icons.Outlined.ContentCopy, null) },
                            onClick = { menu = false; onCopy() },
                        )
                        if (Code.parse(d.code) != null) DropdownMenuItem(
                            text = { Text(stringResource(R.string.qr_share_device)) },
                            leadingIcon = { Icon(Icons.Outlined.QrCode2, null) },
                            onClick = { menu = false; onShareQr() },
                        )
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.delete)) },
                            leadingIcon = { Icon(Icons.Outlined.DeleteOutline, null) },
                            onClick = { menu = false; onDelete() },
                        )
                    }
                }
            }
        }
    }
}

/** 剪贴板里有没有文本（只看描述，不读内容：Android 12+ 读剪贴板会弹出提示） */
@Composable
private fun rememberClipHasText(): Boolean {
    val ctx = LocalContext.current
    val owner = LocalLifecycleOwner.current
    var has by remember { mutableStateOf(false) }
    DisposableEffect(owner) {
        val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        fun check() {
            has = runCatching {
                cm.hasPrimaryClip() && cm.primaryClipDescription?.let {
                    it.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN) || it.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML)
                } == true
            }.getOrDefault(false)
        }
        val listener = ClipboardManager.OnPrimaryClipChangedListener { check() }
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_RESUME) check() }
        owner.lifecycle.addObserver(obs)
        cm.addPrimaryClipChangedListener(listener)
        check()
        onDispose {
            owner.lifecycle.removeObserver(obs)
            cm.removePrimaryClipChangedListener(listener)
        }
    }
    return has
}

private fun presetShortTick(p: Preset, zh: Boolean): String = if (zh) {
    when (p) {
        Preset.SAVER -> "省流"
        Preset.BALANCED -> "均衡"
        Preset.SMOOTH -> "流畅"
        Preset.HD -> "2K"
        Preset.NATIVE -> "原画"
        Preset.ULTRA -> "90Hz"
        Preset.EXTREME -> "120Hz"
    }
} else {
    when (p) {
        Preset.SAVER -> "Save"
        Preset.BALANCED -> "Bal"
        Preset.SMOOTH -> "60p"
        Preset.HD -> "2K"
        Preset.NATIVE -> "Raw"
        Preset.ULTRA -> "90Hz"
        Preset.EXTREME -> "120Hz"
    }
}

private fun presetAccentColor(p: Preset, dark: Boolean): Color = when (p) {
    Preset.SAVER -> if (dark) Color(0xFF10B981) else Color(0xFF059669)
    Preset.BALANCED -> if (dark) Color(0xFF3B82F6) else Color(0xFF2563EB)
    Preset.SMOOTH -> if (dark) Color(0xFF4F7CFF) else Color(0xFF3D52DE)
    Preset.HD -> if (dark) Color(0xFF6366F1) else Color(0xFF4F46E5)
    Preset.NATIVE -> if (dark) Color(0xFF8B5CF6) else Color(0xFF7C3AED)
    Preset.ULTRA -> if (dark) Color(0xFFC026D3) else Color(0xFFA21CAF)
    Preset.EXTREME -> if (dark) Color(0xFFF43F5E) else Color(0xFFE11D48)
}

/** 从连续弹簧进度 pos ∈ [0, Preset.entries.lastIndex] 实时插值规格读数，确保轨道、液态滑钮、顶部数值同弹簧同步变化 */
private fun presetInterpolatedSpecText(pos: Float, entries: List<Quality>): String {
    val maxIdx = (entries.size - 1).coerceAtLeast(1)
    val clamped = pos.coerceIn(0f, maxIdx.toFloat())
    val lo = floor(clamped.toDouble()).toInt().coerceIn(0, maxIdx)
    val hi = (lo + 1).coerceAtMost(maxIdx)
    val frac = clamped - lo
    val a = entries[lo]
    val b = entries[hi]
    val nearest = entries[clamped.roundToInt().coerceIn(0, maxIdx)]
    val res = if (nearest.maxShort > 0) "${nearest.maxShort}p" else "1:1"
    val fps = (a.fps + (b.fps - a.fps) * frac).roundToInt()
    val kbps = a.kbps + (b.kbps - a.kbps) * frac
    val mbpsVal = kbps / 1000f
    val mbps = when {
        mbpsVal >= 10f && frac > 0f -> "${mbpsVal.roundToInt()}M"
        abs(mbpsVal - mbpsVal.roundToInt()) < 0.05f -> "${mbpsVal.roundToInt()}M"
        else -> "${"%.1f".format(mbpsVal)}M"
    }
    return "$res · ${fps}fps · $mbps"
}

private val SLIDER_GRADIENT_COLORS = listOf(
    Color(0xFF10B981),
    Color(0xFF3B82F6),
    Color(0xFF6366F1),
    Color(0xFFA855F7),
    Color(0xFFF43F5E),
)

@Composable
internal fun QualityDeck(
    selected: Preset,
    codec: String,
    enabled: Boolean = true,
    custom: Quality? = null,
    monitorHz: Int? = null,
    simpleMode: Boolean = false,
    onSelect: (Preset) -> Unit,
) {
    val isDark = LocalAirhandDark.current
    val haptic = LocalHapticFeedback.current
    val isZh = LocalContext.current.resources.configuration.locales[0].language == "zh"
    val presets = if (simpleMode) {
        listOf(Preset.SAVER, Preset.BALANCED, Preset.HD, Preset.EXTREME)
    } else {
        Preset.entries
    }
    val specs = remember(monitorHz, simpleMode) {
        presets.map { preset ->
            if (monitorHz == null) preset.quality(Codec.H264) else preset.monitorQuality(Codec.H264, monitorHz)
        }
    }
    val count = presets.size
    val maxIdx = presets.lastIndex
    val activeIdx = presets.indexOf(selected).takeIf { it >= 0 }
        ?: presets.indices.minByOrNull { abs(presets[it].ordinal - selected.ordinal) }
        ?: 1
    val title = stringResource(R.string.menu_quality)
    val codecLabel = Codec.fromWire(codec)?.label?.substringBefore(" /") ?: if (isZh) "自动" else "Auto"
    val currentOnSelect by rememberUpdatedState(onSelect)
    val currentSelected by rememberUpdatedState(selected.takeIf { custom == null })
    fun commit(pos: Float): Boolean {
        val next = presets[pos.roundToInt().coerceIn(0, maxIdx)]
        if (!enabled || next == currentSelected) return false
        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
        currentOnSelect(next)
        return true
    }

    // 拖动直接更新预览。松手或取消时只启动一次吸附动画。
    var dragging by remember { mutableStateOf(false) }
    var preview by remember { mutableFloatStateOf(activeIdx.toFloat()) }
    val springPos = remember { Animatable(activeIdx.toFloat()) }
    var returning by remember { mutableStateOf(false) }
    LaunchedEffect(activeIdx, dragging) {
        if (dragging) return@LaunchedEffect
        if (returning) {
            springPos.snapTo(preview)
            returning = false
        }
        springPos.animateTo(activeIdx.toFloat(), spring(dampingRatio = 0.7f, stiffness = 360f))
    }
    val pos = (if (dragging || returning) preview else springPos.value).coerceIn(0f, maxIdx.toFloat())
    val press by animateFloatAsState(if (dragging) 1f else 0f, label = "qualityPress")
    val stretch = if (dragging) 0f else (springPos.velocity * 0.015f).coerceIn(-0.16f, 0.16f)
    val displayIdx = pos.roundToInt()
    val displayPreset = presets[displayIdx]
    val customLabel = stringResource(R.string.quality_custom)
    val spec = if (custom != null && !dragging) {
        val res = if (custom.maxShort > 0) "${custom.maxShort}p" else "1:1"
        val mbps = (custom.kbps / 1000.0).toString().removeSuffix(".0")
        "$res · ${custom.fps}fps · ${mbps}M"
    } else {
        presetInterpolatedSpecText(pos, specs)
    }
    val accent by animateColorAsState(presetAccentColor(displayPreset, isDark), label = "qualityAccent")
    val wellBg = if (isDark) Color(0xFF20283A) else Color(0xFFE9EFF9)
    val wellBorder = if (dragging) {
        accent.copy(alpha = 0.44f)
    } else if (isDark) {
        Color.White.copy(alpha = 0.06f)
    } else {
        Color(0xFF1E293B).copy(alpha = 0.04f)
    }

    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val fontScale = LocalDensity.current.fontScale
        val compact = maxWidth.value < (if (isZh) 370f else 420f) * fontScale
        val tickSize = ((maxWidth.value - 6f) / count / 3.5f / fontScale).coerceIn(8f, 11.5f).sp
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            @Composable
            fun Tier() {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        title,
                        style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    Surface(
                        shape = RoundedCornerShape(999.dp),
                        color = accent.copy(alpha = if (isDark) 0.17f else 0.11f),
                        modifier = Modifier.graphicsLayer {
                            val s = 1f + press * 0.045f
                            scaleX = s
                            scaleY = s
                        },
                    ) {
                        Text(
                            if (custom != null && !dragging) customLabel else presetName(displayPreset),
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = accent,
                            modifier = Modifier.padding(horizontal = 9.dp, vertical = 2.dp),
                        )
                    }
                }
            }
            @Composable
            fun Spec() {
                Surface(
                    shape = RoundedCornerShape(999.dp),
                    color = accent.copy(alpha = if (isDark) 0.14f else 0.09f),
                    modifier = Modifier.graphicsLayer {
                        val s = 1f + press * 0.035f
                        scaleX = s
                        scaleY = s
                    },
                ) {
                    val badgeText = if (simpleMode && (custom == null || dragging)) {
                        when (displayPreset) {
                            Preset.SAVER -> if (isZh) "省流量 · 移动网络" else "Data saver"
                            Preset.BALANCED, Preset.SMOOTH -> if (isZh) "日常推荐" else "Everyday"
                            Preset.HD, Preset.NATIVE -> if (isZh) "高清追剧" else "Sharp HD"
                            Preset.ULTRA, Preset.EXTREME -> if (isZh) "电竞高刷" else "High FPS"
                        }
                    } else {
                        "$spec · $codecLabel"
                    }
                    Text(
                        badgeText,
                        fontFamily = if (simpleMode && (custom == null || dragging)) null else Mono,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = accent,
                        modifier = Modifier.padding(horizontal = 9.dp, vertical = 2.dp),
                    )
                }
            }
            if (compact) {
                Tier()
                Spec()
            } else {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically) {
                    Tier()
                    Spec()
                }
            }
            val description = if (custom != null) "$customLabel · $spec" else presetName(selected)
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(46.dp)
                    .clip(RoundedCornerShape(999.dp))
                    .background(wellBg)
                    .border(1.dp, wellBorder, RoundedCornerShape(999.dp))
                    .clearAndSetSemantics {
                        contentDescription = title
                        stateDescription = description
                        progressBarRangeInfo = ProgressBarRangeInfo(activeIdx.toFloat(), 0f..maxIdx.toFloat(), maxIdx - 1)
                        if (enabled) setProgress { commit(it) } else disabled()
                    }
                    .pointerInput(enabled, selected, custom, codec, monitorHz, simpleMode) {
                        if (!enabled) return@pointerInput
                        val pad = 3.dp.toPx()
                        awaitEachGesture {
                            val down = awaitFirstDown()
                            val slot = (size.width - 2f * pad).coerceAtLeast(1f) / count
                            try {
                                while (true) {
                                    val event = awaitPointerEvent()
                                    val point = event.changes.singleOrNull() ?: break
                                    if (point.id != down.id || point.isConsumed) break
                                    val travel = point.position - down.position
                                    val next = ((point.position.x - pad) / slot - 0.5f).coerceIn(0f, maxIdx.toFloat())
                                    if (!dragging && abs(travel.y) > viewConfiguration.touchSlop && abs(travel.y) > abs(travel.x)) break
                                    if (!point.pressed) {
                                        point.consume()
                                        commit(next)
                                        break
                                    }
                                    if (!dragging && abs(travel.x) < viewConfiguration.touchSlop) continue
                                    point.consume()
                                    preview = next
                                    dragging = true
                                }
                            } finally {
                                returning = dragging
                                dragging = false
                            }
                        }
                    },
            ) {
                Canvas(modifier = Modifier.fillMaxSize()) {
                    val pad = 3.dp.toPx()
                    val innerW = (size.width - pad * 2f).coerceAtLeast(1f)
                    val innerH = (size.height - pad * 2f).coerceAtLeast(1f)
                    val slotW = innerW / count
                    val radius = innerH / 2f

                    // 1) 光谱液态能量填充
                    val fillW = (slotW * (pos + 0.88f)).coerceIn(minOf(innerH, innerW), innerW)
                    val fillAlpha = if (isDark) 0.34f else 0.24f
                    drawRoundRect(
                        brush = Brush.horizontalGradient(
                            colors = SLIDER_GRADIENT_COLORS.map { it.copy(alpha = fillAlpha) },
                            startX = pad,
                            endX = pad + innerW,
                        ),
                        topLeft = Offset(pad, pad),
                        size = Size(fillW, innerH),
                        cornerRadius = CornerRadius(radius, radius),
                    )

                    // 2) 液态玻璃水滴本体（按压膨起 + 拖动速度体积守恒拉伸）
                    val absStretch = abs(stretch)
                    val scaleX = 1f + press * 0.06f + absStretch
                    val scaleY = (1f + press * 0.10f - absStretch * 0.35f).coerceIn(0.84f, 1.12f)
                    val dropW = (slotW * scaleX).coerceAtMost(innerW)
                    val dropH = (innerH * scaleY).coerceAtMost(size.height - 2f)
                    val centerX = (pad + slotW * (pos + 0.5f)).coerceIn(pad + dropW / 2f, size.width - pad - dropW / 2f)
                    val centerY = size.height / 2f
                    val left = centerX - dropW / 2f
                    val top = centerY - dropH / 2f
                    val dropR = dropH / 2f

                    // 水滴底色 + 焦散光晕
                    val bodyBrush = if (isDark) {
                        Brush.verticalGradient(
                            colors = listOf(
                                accent.copy(alpha = 0.52f),
                                Color(0xFF141C2E).copy(alpha = 0.72f),
                                accent.copy(alpha = 0.58f),
                            ),
                            startY = top,
                            endY = top + dropH,
                        )
                    } else {
                        Brush.verticalGradient(
                            colors = listOf(
                                Color.White.copy(alpha = if (dragging) 0.88f else 0.96f),
                                Color(0xFFF6F9FF).copy(alpha = if (dragging) 0.76f else 0.92f),
                                accent.copy(alpha = if (dragging) 0.24f else 0.16f),
                            ),
                            startY = top,
                            endY = top + dropH,
                        )
                    }
                    drawRoundRect(
                        brush = bodyBrush,
                        topLeft = Offset(left, top),
                        size = Size(dropW, dropH),
                        cornerRadius = CornerRadius(dropR, dropR),
                    )
                    // 顶部随速度微偏移的液态镜面高光
                    val specCenterX = centerX - stretch * dropW * 0.45f
                    drawRoundRect(
                        brush = Brush.radialGradient(
                            colors = listOf(
                                Color.White.copy(alpha = if (isDark) 0.34f else 0.58f),
                                Color.Transparent,
                            ),
                            center = Offset(specCenterX, top + dropH * 0.12f),
                            radius = dropW * 0.68f,
                        ),
                        topLeft = Offset(left, top),
                        size = Size(dropW, dropH),
                        cornerRadius = CornerRadius(dropR, dropR),
                    )

                    // 玻璃边缘折射描边（上白下色）
                    drawRoundRect(
                        brush = Brush.verticalGradient(
                            colors = listOf(
                                Color.White.copy(alpha = if (isDark) 0.52f else 0.92f),
                                accent.copy(alpha = if (isDark) 0.45f else 0.38f),
                            ),
                            startY = top,
                            endY = top + dropH,
                        ),
                        topLeft = Offset(left, top),
                        size = Size(dropW, dropH),
                        cornerRadius = CornerRadius(dropR, dropR),
                        style = Stroke(width = 1.dp.toPx()),
                    )
                }
                // 中层单行 7 档刻度文字（始终锐利无模糊）
                Row(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(horizontal = 3.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    presets.forEachIndexed { idx, p ->
                        val active = idx == displayIdx
                        Box(
                            modifier = Modifier.weight(1f),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = if (monitorHz != null && p.fps > 60) "${p.kbps / 1000}M" else presetShortTick(p, isZh),
                                fontSize = tickSize,
                                fontWeight = if (active) FontWeight.Bold else FontWeight.Medium,
                                color = when {
                                    active && isDark -> Color.White
                                    active -> accent
                                    else -> MaterialTheme.colorScheme.onSurfaceVariant
                                },
                                textAlign = TextAlign.Center,
                                maxLines = 1,
                                softWrap = false,
                                modifier = Modifier.graphicsLayer {
                                    val s = if (active) 1.06f else 1f
                                    scaleX = s
                                    scaleY = s
                                },
                            )
                        }
                    }
                }
            }
        }
    }
}
