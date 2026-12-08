package app.airhand.android.ui.phone

import android.app.Activity
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.DevicesOther
import androidx.compose.material.icons.outlined.Edit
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
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.VerticalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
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
import app.airhand.android.core.DiscoveredHost
import app.airhand.android.core.OsKind
import app.airhand.android.core.PathKind
import app.airhand.android.core.Preset
import app.airhand.android.core.Problem
import app.airhand.android.core.QrInvite
import app.airhand.android.core.ServerState
import app.airhand.android.core.VirtualDisplaySpec
import app.airhand.android.data.SavedDevice
import app.airhand.android.host.HostState
import app.airhand.android.ui.CodeInput
import app.airhand.android.ui.ContentMaxWidth
import app.airhand.android.ui.DeviceArtworkPlate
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
import app.airhand.android.ui.OsAvatar
import app.airhand.android.ui.PageHeader
import app.airhand.android.ui.SectionTitle
import app.airhand.android.ui.ServerPill
import app.airhand.android.ui.SettingsGroupCard
import app.airhand.android.ui.session.SessionActivity
import app.airhand.android.ui.session.deviceMaxRefreshHz
import app.airhand.android.ui.theme.Brand
import app.airhand.android.ui.theme.LocalAirhandDark
import app.airhand.android.ui.theme.Mono
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private data class PairingPrompt(
    val target: String,
    val problem: Problem,
    val monitorMode: Boolean,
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
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val focus = LocalFocusManager.current
    val server by app.controller.server.collectAsState()
    val account by app.account.state.collectAsState()
    val serverManaged = BuildConfig.LOCK_SERVERS || (account.enabled && account.loggedIn)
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
    val phase = session?.phase?.collectAsState()?.value

    var code by rememberSaveable { mutableStateOf("") }
    var directMode by rememberSaveable { mutableStateOf(app.settings.value.server.isBlank()) }
    var directAddr by rememberSaveable { mutableStateOf("") }
    var scanningLan by remember { mutableStateOf(false) }
    var lanScanned by remember { mutableStateOf(false) }
    var lanHosts by remember { mutableStateOf<List<DiscoveredHost>>(emptyList()) }
    var error by remember { mutableStateOf<String?>(null) }
    var errorCode by remember { mutableStateOf<String?>(null) }
    var serverDetails by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf<SavedDevice?>(null) }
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
                askUser = PairingPrompt(s.code, phase.reason, s.monitorMode, directAddr = s.directAddr, hostKey = s.hostKey)
            }
            app.endSession(s)
        }
        // 连上了：这台已经在“我的设备”里，输入框清空
        if (phase is RemoteSession.Phase.Live && s.directAddr == null && Code.parse(code) == s.code) code = ""
    }

    fun connect(c: String, monitorMode: Boolean = false, viewOnly: Boolean = false) {
        val parsed = Code.parse(c)
        if (parsed == null) {
            error = ctx.getString(R.string.problem_invalid_code)
            errorCode = c
            return
        }
        // 已经在连这台了（连点两下、输入法重复提交）
        val cur = app.session.value
        val effViewOnly = viewOnly || monitorMode
        if (cur != null && cur.directAddr == null && cur.code == parsed && cur.monitorMode == monitorMode && cur.viewOnly == effViewOnly && cur.phase.value !is RemoteSession.Phase.Failed && cur.phase.value !is RemoteSession.Phase.Closed) {
            if (app.sessionSuspended.value) {
                app.setSessionSuspended(false)
                ctx.startActivity(Intent(ctx, app.airhand.android.ui.session.SessionActivity::class.java))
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
        if (directAddr.trim() != trimmed && directAddr.isNotBlank()) {
            directAddr = trimmed
        }
        val cur = app.session.value
        if (cur != null && cur.directAddr == trimmed && cur.monitorMode == monitorMode && cur.phase.value !is RemoteSession.Phase.Failed && cur.phase.value !is RemoteSession.Phase.Closed) {
            if (app.sessionSuspended.value) {
                app.setSessionSuspended(false)
                ctx.startActivity(Intent(ctx, app.airhand.android.ui.session.SessionActivity::class.java))
            }
            return
        }
        error = null
        errorCode = null
        app.startDirectSession(
            addr = trimmed,
            viewOnly = monitorMode,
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
        scope.launch {
            val hints = buildList {
                addAll(app.settings.value.cachedPeerDirectAddrs)
                devices.forEach { d ->
                    d.hostName.trim().takeIf { it.isNotEmpty() }?.let { add(it) }
                }
                directAddr.trim().takeIf { it.isNotEmpty() }?.let { add(it) }
            }.distinct()
            val found = withContext(Dispatchers.IO) { app.controller.discoverLan(1000, hints) }
            lanHosts = found
            lanScanned = true
            scanningLan = false
        }
    }

    var selectedDeviceCode by rememberSaveable { mutableStateOf<String?>(null) }
    val isDualPane = LocalConfiguration.current.screenWidthDp >= 840 && devices.isNotEmpty()
    val busyCode = session?.code.takeIf { phase is RemoteSession.Phase.Connecting }
    val waitingCode = session?.code.takeIf { phase is RemoteSession.Phase.WaitingHost }
    val filteredDevices = remember(devices, deviceQuery) {
        val q = deviceQuery.trim()
        if (q.isEmpty()) devices
        else {
            val digits = q.filter(Char::isDigit)
            devices.filter { d ->
                d.title().contains(q, ignoreCase = true) ||
                    d.hostName.contains(q, ignoreCase = true) ||
                    (digits.isNotEmpty() && d.code.contains(digits))
            }
        }
    }

    val selectedDevice = remember(filteredDevices, selectedDeviceCode) {
        filteredDevices.firstOrNull { it.code == selectedDeviceCode } ?: filteredDevices.firstOrNull()
    }

    Row(modifier.fillMaxSize()) {
    LazyColumn(
        modifier = if (isDualPane) Modifier.width(390.dp).fillMaxHeight() else Modifier.fillMaxSize(),
        horizontalAlignment = Alignment.CenterHorizontally,
        contentPadding = PaddingValues(bottom = 28.dp),
    ) {
        item {
            PageHeader(
                title = stringResource(R.string.app_name),
                leading = { Logo(30.dp) },
                actions = {
                    IconButton(onClick = { directScanLauncher.launch(Intent(ctx, QrScannerActivity::class.java)) }) {
                        Icon(Icons.Outlined.QrCodeScanner, stringResource(R.string.qr_scan))
                    }
                    Spacer(Modifier.width(4.dp))
                    ServerPill(server, onClick = if (serverManaged) null else ({ serverDetails = true }))
                },
            )
        }

        item {
            Card(
                Modifier
                    .widthIn(max = ContentMaxWidth)
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 6.dp),
                shape = RoundedCornerShape(22.dp),
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
                border = cardBorder(),
            ) {
                Column(Modifier.padding(18.dp).animateContentSize(spring(stiffness = Spring.StiffnessMediumLow))) {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(stringResource(R.string.connect_title), style = MaterialTheme.typography.titleMedium)
                            Text(
                                stringResource(if (directMode) R.string.connect_direct_hint else R.string.connect_hint),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        if (!directMode && busyCode == null && clipHasText) {
                            TextButton(
                                onClick = {
                                    val found = Code.find(app.clipboard.read())
                                    if (found != null) {
                                        code = found
                                        connect(found)
                                    } else {
                                        scope.launch { snackbar.showSnackbar(ctx.getString(R.string.connect_no_code_in_clipboard)) }
                                    }
                                },
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                            ) {
                                Icon(Icons.Outlined.ContentPaste, null, Modifier.size(15.dp))
                                Spacer(Modifier.width(4.dp))
                                Text(stringResource(R.string.connect_paste))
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
                    Spacer(Modifier.height(10.dp))
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (!directMode) {
                            Button(
                                onClick = { directMode = false },
                                enabled = busyCode == null,
                                shape = RoundedCornerShape(10.dp),
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 6.dp),
                                modifier = Modifier.weight(1f),
                            ) { Text(stringResource(R.string.connect_mode_relay), maxLines = 1, overflow = TextOverflow.Ellipsis) }
                            OutlinedButton(
                                onClick = { directMode = true },
                                enabled = busyCode == null,
                                shape = RoundedCornerShape(10.dp),
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 6.dp),
                                modifier = Modifier.weight(1f),
                            ) { Text(stringResource(R.string.connect_mode_direct), maxLines = 1, overflow = TextOverflow.Ellipsis) }
                        } else {
                            OutlinedButton(
                                onClick = { directMode = false },
                                enabled = busyCode == null,
                                shape = RoundedCornerShape(10.dp),
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 6.dp),
                                modifier = Modifier.weight(1f),
                            ) { Text(stringResource(R.string.connect_mode_relay), maxLines = 1, overflow = TextOverflow.Ellipsis) }
                            Button(
                                onClick = { directMode = true },
                                enabled = busyCode == null,
                                shape = RoundedCornerShape(10.dp),
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 6.dp),
                                modifier = Modifier.weight(1f),
                            ) { Text(stringResource(R.string.connect_mode_direct), maxLines = 1, overflow = TextOverflow.Ellipsis) }
                        }
                    }
                    Spacer(Modifier.height(12.dp))
                    if (!directMode) {
                        CodeInput(
                            value = code,
                            onValueChange = {
                                code = it
                                if (errorCode != null) {
                                    error = null
                                    errorCode = null
                                }
                            },
                            onComplete = { connect(it) },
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
                        Spacer(Modifier.height(14.dp))
                        PreConnectQualityDeck(
                            selected = activePreset,
                            enabled = busyCode == null,
                            onSelect = { chosen -> app.updateSettings { it.copy(preset = chosen.id) } },
                        )
                        Spacer(Modifier.height(14.dp))
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            OutlinedButton(
                                onClick = { connect(code, monitorMode = true) },
                                enabled = code.length == 6 && busyCode == null,
                                shape = RoundedCornerShape(13.dp),
                                modifier = Modifier.weight(1f).height(46.dp),
                            ) {
                                Icon(Icons.Outlined.Monitor, null, Modifier.size(18.dp))
                                Spacer(Modifier.width(6.dp))
                                Text(stringResource(R.string.connect_second_monitor), maxLines = 1)
                            }
                            Button(
                                onClick = { connect(code, monitorMode = false) },
                                enabled = code.length == 6 && busyCode == null,
                                shape = RoundedCornerShape(13.dp),
                                modifier = Modifier.weight(1f).height(46.dp),
                            ) {
                                if (busyCode != null && busyCode == Code.parse(code)) {
                                    CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = MaterialTheme.colorScheme.onPrimary)
                                    Spacer(Modifier.width(8.dp))
                                    Text(stringResource(R.string.connecting), maxLines = 1)
                                } else {
                                    Text(stringResource(R.string.connect), maxLines = 1)
                                }
                            }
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
                            label = { Text(stringResource(R.string.connect_direct_addr)) },
                            placeholder = { Text("192.168.1.10 / pc.ts.net") },
                            trailingIcon = {
                                TextButton(
                                    onClick = { scanLanHosts() },
                                    enabled = !scanningLan && busyCode == null,
                                    contentPadding = PaddingValues(horizontal = 8.dp),
                                ) {
                                    if (scanningLan) {
                                        CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp)
                                        Spacer(Modifier.width(4.dp))
                                        Text(stringResource(R.string.connect_scanning_lan), style = MaterialTheme.typography.labelMedium)
                                    } else {
                                        Text(stringResource(R.string.connect_scan_lan), style = MaterialTheme.typography.labelMedium)
                                    }
                                }
                            },
                            shape = RoundedCornerShape(13.dp),
                            modifier = Modifier.fillMaxWidth(),
                        )
                        if (lanHosts.isNotEmpty()) {
                            Spacer(Modifier.height(8.dp))
                            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                lanHosts.forEach { h ->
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
                                    Surface(
                                        shape = RoundedCornerShape(12.dp),
                                        color = MaterialTheme.colorScheme.surfaceContainerHigh,
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .clickable(enabled = endpoint.isNotEmpty() && busyCode == null) {
                                                directAddr = endpoint
                                                connectDirect(endpoint, hostKey = h.hostKey, hostOs = OsKind.of(h.os))
                                            },
                                    ) {
                                        Row(
                                            Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                        ) {
                                            OsAvatar(h.os, 30.dp)
                                            Spacer(Modifier.width(10.dp))
                                            Column(Modifier.weight(1f)) {
                                                Text(h.hostName, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                                Text(
                                                    "$endpoint · ${stringResource(kindRes)}",
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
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
                        Spacer(Modifier.height(14.dp))
                        PreConnectQualityDeck(
                            selected = activePreset,
                            enabled = busyCode == null,
                            onSelect = { chosen -> app.updateSettings { it.copy(preset = chosen.id) } },
                        )
                        Spacer(Modifier.height(14.dp))
                        val canDirect = directAddr.trim().isNotEmpty() && busyCode == null
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            OutlinedButton(
                                onClick = { connectDirect(directAddr, monitorMode = true) },
                                enabled = canDirect,
                                shape = RoundedCornerShape(13.dp),
                                modifier = Modifier.weight(1f).height(46.dp),
                            ) {
                                Icon(Icons.Outlined.Monitor, null, Modifier.size(18.dp))
                                Spacer(Modifier.width(6.dp))
                                Text(stringResource(R.string.connect_second_monitor), maxLines = 1)
                            }
                            Button(
                                onClick = { connectDirect(directAddr, monitorMode = false) },
                                enabled = canDirect,
                                shape = RoundedCornerShape(13.dp),
                                modifier = Modifier.weight(1f).height(46.dp),
                            ) {
                                if (busyCode != null && busyCode == directAddr.trim()) {
                                    CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = MaterialTheme.colorScheme.onPrimary)
                                    Spacer(Modifier.width(8.dp))
                                    Text(stringResource(R.string.connecting), maxLines = 1)
                                } else {
                                    Text(stringResource(R.string.connect_direct_go), maxLines = 1)
                                }
                            }
                        }
                    }
                }
            }
        }

        // 会话还在（例如按了主页键离开了远程画面）：一键回去
        val s = session
        if (s != null && (phase is RemoteSession.Phase.Live || phase is RemoteSession.Phase.Reconnecting)) {
            item {
                ActiveSessionCard(
                    name = s.hostName.collectAsState().value.ifBlank { s.directAddr ?: Code.format(s.code) },
                    os = s.hostOs.collectAsState().value,
                    monitorMode = s.monitorMode,
                    onOpen = { ctx.startActivity(Intent(ctx, SessionActivity::class.java)) },
                    onDisconnect = { app.endSession(s) },
                )
            }
        }

        if (server is ServerState.Disconnected) {
            item {
                ServerProblemCard(
                    text = (server as ServerState.Disconnected).let { Messages.problem(ctx, it.reason) },
                    onOpenSettings = if (serverManaged) null else onOpenSettings,
                )
            }
        }

        item { SectionTitle(stringResource(R.string.my_devices), modifier = Modifier.widthIn(max = ContentMaxWidth), count = devices.size.takeIf { it > 0 }) }
        if (devices.size >= 5) {
            item {
                OutlinedTextField(
                    value = deviceQuery,
                    onValueChange = { deviceQuery = it },
                    singleLine = true,
                    leadingIcon = { Icon(Icons.Outlined.Search, null, Modifier.size(18.dp)) },
                    placeholder = { Text(stringResource(R.string.my_devices)) },
                    shape = RoundedCornerShape(14.dp),
                    modifier = Modifier
                        .widthIn(max = ContentMaxWidth)
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 4.dp),
                )
            }
        }
        if (devices.isEmpty()) {
            item { EmptyDevices() }
        } else if (filteredDevices.isEmpty()) {
            item {
                SettingsGroupCard(modifier = Modifier.widthIn(max = ContentMaxWidth)) {
                    Text(
                        stringResource(R.string.my_devices_empty),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 18.dp, vertical = 16.dp),
                    )
                }
            }
        } else {
            item {
                SettingsGroupCard(modifier = Modifier.widthIn(max = ContentMaxWidth)) {
                    filteredDevices.forEachIndexed { idx, d ->
                        if (idx > 0) {
                            HorizontalDivider(
                                Modifier.padding(start = 66.dp, end = 16.dp),
                                thickness = 0.5.dp,
                                color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
                            )
                        }
                        DeviceRow(
                            d = d,
                            selected = isDualPane && selectedDevice?.code == d.code,
                            connecting = busyCode == d.code,
                            waiting = waitingCode == d.code,
                            error = if (errorCode == d.code && code != d.code) error else null,
                            onClick = {
                                if (isDualPane) {
                                    selectedDeviceCode = d.code
                                } else {
                                    if (waitingCode == d.code || busyCode == d.code) return@DeviceRow
                                    connect(d.code, monitorMode = false, viewOnly = false)
                                }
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
                            onUnlock = if (OsKind.of(d.hostOs) == OsKind.WINDOWS) ({ unlocking = d }) else null,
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
                            onPower = if (OsKind.of(d.hostOs) == OsKind.WINDOWS) {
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
                }
            }
        }
    }
    if (isDualPane && selectedDevice != null) {
        VerticalDivider(thickness = 1.dp, color = MaterialTheme.colorScheme.outlineVariant)
        StudioDeviceInspectorPane(
            d = selectedDevice,
            connecting = busyCode == selectedDevice.code,
            waiting = waitingCode == selectedDevice.code,
            error = if (errorCode == selectedDevice.code && code != selectedDevice.code) error else null,
            onConnect = { connect(selectedDevice.code, monitorMode = false, viewOnly = false) },
            onViewOnly = { connect(selectedDevice.code, monitorMode = false, viewOnly = true) },
            onMonitor = if (OsKind.of(selectedDevice.hostOs).let { it != OsKind.ANDROID && it != OsKind.IOS }) {
                { connect(selectedDevice.code, monitorMode = true) }
            } else {
                null
            },
            onCancel = { app.endSession() },
            onRename = { renaming = selectedDevice },
            onUnlock = if (OsKind.of(selectedDevice.hostOs) == OsKind.WINDOWS) ({ unlocking = selectedDevice }) else null,
            onExplorer = if (OsKind.of(selectedDevice.hostOs).let { it != OsKind.ANDROID && it != OsKind.IOS }) {
                { explorerDevice = selectedDevice }
            } else {
                null
            },
            onTerminal = if (OsKind.of(selectedDevice.hostOs).let { it != OsKind.ANDROID && it != OsKind.IOS }) {
                { terminalDevice = selectedDevice to null }
            } else {
                null
            },
            onPower = if (OsKind.of(selectedDevice.hostOs) == OsKind.WINDOWS) {
                { action ->
                    if (action == "lock") {
                        executeDevicePower(selectedDevice, action)
                    } else {
                        confirmingPower = selectedDevice to action
                    }
                }
            } else {
                null
            },
            onCopy = {
                app.clipboard.write(Code.format(selectedDevice.code))
                scope.launch { snackbar.showSnackbar(ctx.getString(R.string.copied)) }
            },
            onShareQr = { sharingDevice = selectedDevice },
            onDelete = { deleting = selectedDevice },
            modifier = Modifier.weight(1f).fillMaxHeight(),
        )
    }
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
                        viewOnly = prompt.monitorMode,
                        hostKey = prompt.hostKey,
                        pairing = pin,
                        monitorMode = prompt.monitorMode,
                        initialExtend = if (prompt.monitorMode) nativeMonitorSpec(null) else null,
                    )
                } else {
                    val knownOs = devices.firstOrNull { d -> d.code == prompt.target }?.hostOs?.let(OsKind::of)
                    app.startSession(
                        prompt.target,
                        viewOnly = prompt.monitorMode,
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
        WindowsUnlockDialog(
            code = d.code,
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
        val locked = serverManaged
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
private fun ActiveSessionCard(name: String, os: String, monitorMode: Boolean, onOpen: () -> Unit, onDisconnect: () -> Unit) {
    Card(
        onClick = onOpen,
        modifier = Modifier
            .widthIn(max = ContentMaxWidth)
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 4.dp),
        shape = RoundedCornerShape(16.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.primaryContainer),
    ) {
        Row(Modifier.padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            OsAvatar(os, 40.dp)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(name, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(
                    stringResource(if (monitorMode) R.string.monitor_active else R.string.session_active),
                    style = MaterialTheme.typography.bodySmall,
                )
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
        shape = RoundedCornerShape(16.dp),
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
private fun DeviceRow(
    d: SavedDevice,
    modifier: Modifier = Modifier,
    selected: Boolean = false,
    connecting: Boolean,
    waiting: Boolean,
    error: String?,
    onClick: () -> Unit,
    onViewOnly: () -> Unit,
    onMonitor: (() -> Unit)?,
    onCancel: () -> Unit,
    onRename: () -> Unit,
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
            .background(if (selected) MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.55f) else Color.Transparent)
            .clickable(onClick = onClick)
            .padding(start = 16.dp, top = 11.dp, bottom = 11.dp, end = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        DeviceArtworkPlate(
            os = d.hostOs,
            name = d.title(),
            live = connecting || waiting,
            modifier = Modifier.size(width = 50.dp, height = 36.dp),
            cornerRadius = 8.dp,
            contentPadding = 3.dp,
        )
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(
                d.title().ifBlank { Code.format(d.code) },
                style = MaterialTheme.typography.bodyLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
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
            connecting -> Box(Modifier.size(44.dp), contentAlignment = Alignment.Center) {
                CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
            }
            waiting -> TextButton(onClick = onCancel) { Text(stringResource(R.string.cancel)) }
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
                                text = { Text(stringResource(R.string.win_unlock_title)) },
                                leadingIcon = { Icon(Icons.Outlined.LockOpen, null) },
                                onClick = { menu = false; onUnlock() },
                            )
                        }
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.copy_code)) },
                            leadingIcon = { Icon(Icons.Outlined.ContentCopy, null) },
                            onClick = { menu = false; onCopy() },
                        )
                        DropdownMenuItem(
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

private fun presetLabelRes(p: Preset): Int = when (p) {
    Preset.SAVER -> R.string.preset_saver
    Preset.BALANCED -> R.string.preset_balanced
    Preset.SMOOTH -> R.string.preset_smooth
    Preset.HD -> R.string.preset_hd
    Preset.NATIVE -> R.string.preset_native
    Preset.ULTRA -> R.string.preset_ultra
    Preset.EXTREME -> R.string.preset_extreme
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
private fun presetInterpolatedSpecText(pos: Float): String {
    val entries = Preset.entries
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
        mbpsVal >= 10f -> "${mbpsVal.roundToInt()}M"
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

/**
 * Liquid 液态画质滑块（与 Windows 端同架构）：
 * - 同一弹簧（springPos）统一驱动光谱液态填充轨道、液态玻璃水滴滑钮与顶部实时插值规格读数；
 * - 按住拖动零延迟跟手（snapTo）+ 速度耦合液态拉伸形变，松手/点选由阻尼弹簧顺滑吸附并伴随触觉刻度反馈；
 * - 单行通透胶囊容纳全部 7 档（省流 ~ 120Hz），深/浅色双主题下文字始终清晰锐利。
 */
@Composable
private fun PreConnectQualityDeck(
    selected: Preset,
    enabled: Boolean,
    onSelect: (Preset) -> Unit,
) {
    val isDark = LocalAirhandDark.current
    val haptic = LocalHapticFeedback.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val isZh = remember(context) {
        val locales = context.resources.configuration.locales
        locales.size() > 0 && locales[0].language.equals("zh", ignoreCase = true)
    }
    val presets = Preset.entries
    val count = presets.size
    val maxIdx = (count - 1).coerceAtLeast(1)
    val activeIdx = presets.indexOf(selected).coerceAtLeast(0)

    // 唯一物理弹簧状态：轨道、液态水滴、数值读数全部从此同步派生
    val springPos = remember { Animatable(activeIdx.toFloat()) }
    val pressAnim = remember { Animatable(0f) }
    val stretchAnim = remember { Animatable(0f) }
    var dragging by remember { mutableStateOf(false) }

    LaunchedEffect(activeIdx) {
        if (!dragging) {
            springPos.animateTo(
                targetValue = activeIdx.toFloat(),
                animationSpec = spring(dampingRatio = 0.62f, stiffness = 360f),
            )
        }
    }

    val pos = springPos.value
    val press = pressAnim.value
    val stretch = stretchAnim.value
    val displayIdx = pos.roundToInt().coerceIn(0, maxIdx)
    val displayPreset = presets[displayIdx]

    val accent by animateColorAsState(presetAccentColor(displayPreset, isDark), label = "qAccent")
    val wellBg = if (isDark) Color(0xFF0B111E).copy(alpha = 0.64f) else Color(0xFFE0E8F8).copy(alpha = 0.78f)
    val wellBorder = if (dragging) {
        accent.copy(alpha = 0.52f)
    } else if (isDark) {
        Color.White.copy(alpha = 0.12f)
    } else {
        Color(0xFF0F172A).copy(alpha = 0.10f)
    }

    val currentSelected by rememberUpdatedState(selected)
    val currentEnabled by rememberUpdatedState(enabled)
    val currentOnSelect by rememberUpdatedState(onSelect)

    fun rawPosFromX(x: Float, width: Float): Float {
        if (width <= 0f) return activeIdx.toFloat()
        val slotW = width / count
        val startX = slotW / 2f
        val span = (width - slotW).coerceAtLeast(1f)
        return (((x - startX) / span) * maxIdx).coerceIn(0f, maxIdx.toFloat())
    }

    fun commitSnap(nextPos: Float) {
        val nextIdx = nextPos.roundToInt().coerceIn(0, maxIdx)
        val next = presets[nextIdx]
        if (next != currentSelected) {
            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
            currentOnSelect(next)
        }
    }

    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // 顶部标题 + 同一弹簧同步联动的档位胶囊 & 实时插值规格读数
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    stringResource(R.string.menu_quality),
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                Surface(
                    shape = RoundedCornerShape(999.dp),
                    color = accent.copy(alpha = if (isDark) 0.18f else 0.12f),
                    border = BorderStroke(1.dp, accent.copy(alpha = if (isDark) 0.36f else 0.26f)),
                    modifier = Modifier.graphicsLayer {
                        val s = 1f + press * 0.045f
                        scaleX = s
                        scaleY = s
                    },
                ) {
                    Text(
                        stringResource(presetLabelRes(displayPreset)),
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = accent,
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 1.dp),
                    )
                }
            }
            Surface(
                shape = RoundedCornerShape(999.dp),
                color = accent.copy(alpha = if (isDark) 0.14f else 0.09f),
                border = BorderStroke(1.dp, accent.copy(alpha = if (isDark) 0.28f else 0.20f)),
                modifier = Modifier.graphicsLayer {
                    val s = 1f + press * 0.035f
                    scaleX = s
                    scaleY = s
                },
            ) {
                Text(
                    presetInterpolatedSpecText(pos),
                    fontFamily = Mono,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = accent,
                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                )
            }
        }

        // 单行 Liquid 液态玻璃胶囊滑块
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(44.dp)
                .clip(RoundedCornerShape(999.dp))
                .background(wellBg)
                .border(1.dp, wellBorder, RoundedCornerShape(999.dp))
                .pointerInput(Unit) {
                    detectTapGestures { offset ->
                        if (!currentEnabled) return@detectTapGestures
                        val nextPos = rawPosFromX(offset.x, size.width.toFloat())
                        commitSnap(nextPos)
                        val target = nextPos.roundToInt().coerceIn(0, maxIdx).toFloat()
                        scope.launch {
                            springPos.animateTo(
                                targetValue = target,
                                animationSpec = spring(dampingRatio = 0.60f, stiffness = 360f),
                            )
                        }
                    }
                }
                .pointerInput(Unit) {
                    detectHorizontalDragGestures(
                        onDragStart = { offset ->
                            if (!currentEnabled) return@detectHorizontalDragGestures
                            dragging = true
                            val nextPos = rawPosFromX(offset.x, size.width.toFloat())
                            commitSnap(nextPos)
                            scope.launch { springPos.snapTo(nextPos) }
                            scope.launch {
                                pressAnim.animateTo(1f, spring(dampingRatio = 0.72f, stiffness = 500f))
                            }
                        },
                        onHorizontalDrag = { change, dragAmount ->
                            if (!currentEnabled) return@detectHorizontalDragGestures
                            change.consume()
                            val nextPos = rawPosFromX(change.position.x, size.width.toFloat())
                            commitSnap(nextPos)
                            val targetStretch = (dragAmount / 32f).coerceIn(-0.18f, 0.18f)
                            scope.launch {
                                springPos.snapTo(nextPos)
                                stretchAnim.snapTo(stretchAnim.value * 0.45f + targetStretch * 0.55f)
                            }
                        },
                        onDragEnd = {
                            dragging = false
                            val target = springPos.value.roundToInt().coerceIn(0, maxIdx).toFloat()
                            commitSnap(target)
                            scope.launch {
                                springPos.animateTo(
                                    targetValue = target,
                                    animationSpec = spring(dampingRatio = 0.58f, stiffness = 380f),
                                )
                            }
                            scope.launch {
                                pressAnim.animateTo(0f, spring(dampingRatio = 0.65f, stiffness = 420f))
                            }
                            scope.launch {
                                stretchAnim.animateTo(0f, spring(dampingRatio = 0.50f, stiffness = 340f))
                            }
                        },
                        onDragCancel = {
                            dragging = false
                            val target = springPos.value.roundToInt().coerceIn(0, maxIdx).toFloat()
                            scope.launch {
                                springPos.animateTo(
                                    targetValue = target,
                                    animationSpec = spring(dampingRatio = 0.58f, stiffness = 380f),
                                )
                            }
                            scope.launch { pressAnim.animateTo(0f) }
                            scope.launch { stretchAnim.animateTo(0f) }
                        },
                    )
                },
        ) {
            // 底层 Canvas：液态光谱填充 + 液态玻璃水滴底座（由同一 springPos 驱动）
            Canvas(modifier = Modifier.fillMaxSize()) {
                val pad = 3.dp.toPx()
                val innerW = (size.width - pad * 2f).coerceAtLeast(1f)
                val innerH = (size.height - pad * 2f).coerceAtLeast(1f)
                val slotW = innerW / count
                val radius = innerH / 2f

                // 1) 光谱液态能量填充
                val fillW = (slotW * (pos + 0.88f)).coerceIn(innerH, innerW)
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
                            text = presetShortTick(p, isZh),
                            fontSize = 11.5.sp,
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

            // 顶层前表面液态玻璃高光环与镜面反射弧（不拦截触控，强化 Liquid 折射层次）
            Canvas(modifier = Modifier.fillMaxSize()) {
                val pad = 3.dp.toPx()
                val innerW = (size.width - pad * 2f).coerceAtLeast(1f)
                val innerH = (size.height - pad * 2f).coerceAtLeast(1f)
                val slotW = innerW / count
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
        }
    }
}


/** 平板端右侧双栏设备检视面板（Airhand Studio 工业风硬件蓝图 + 一键操作区） */
@Composable
private fun StudioDeviceInspectorPane(
    d: SavedDevice,
    connecting: Boolean,
    waiting: Boolean,
    error: String?,
    onConnect: () -> Unit,
    onViewOnly: () -> Unit,
    onMonitor: (() -> Unit)?,
    onCancel: () -> Unit,
    onRename: () -> Unit,
    onUnlock: (() -> Unit)?,
    onExplorer: (() -> Unit)?,
    onTerminal: (() -> Unit)?,
    onPower: ((String) -> Unit)?,
    onCopy: () -> Unit,
    onShareQr: () -> Unit,
    onDelete: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val ctx = LocalContext.current
    val dark = LocalAirhandDark.current
    val title = d.title().ifBlank { Code.format(d.code) }
    val busy = connecting || waiting

    Column(
        modifier = modifier
            .background(MaterialTheme.colorScheme.background)
            .verticalScroll(rememberScrollState())
            .padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surfaceContainer,
            border = cardBorder(),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                DeviceArtworkPlate(
                    os = d.hostOs,
                    name = title,
                    live = busy,
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(156.dp),
                    cornerRadius = 12.dp,
                    contentPadding = 14.dp,
                )

                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(
                            text = title,
                            style = MaterialTheme.typography.titleLarge,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Spacer(Modifier.height(4.dp))
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text(
                                text = Code.format(d.code),
                                style = MaterialTheme.typography.bodyMedium,
                                fontFamily = Mono,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            if (d.hostOs.isNotBlank()) {
                                Surface(
                                    shape = RoundedCornerShape(6.dp),
                                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                                    border = cardBorder(),
                                ) {
                                    Text(
                                        text = d.hostOs,
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                                    )
                                }
                            }
                        }
                    }
                    Row {
                        IconButton(onClick = onRename) {
                            Icon(Icons.Outlined.Edit, stringResource(R.string.device_rename), Modifier.size(18.dp))
                        }
                        IconButton(onClick = onCopy) {
                            Icon(Icons.Outlined.ContentCopy, stringResource(R.string.copy_code), Modifier.size(18.dp))
                        }
                    }
                }

                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)

                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text(
                        text = stringResource(R.string.my_devices),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Text(
                        text = Messages.ago(ctx, d.lastUsed).ifBlank { "—" },
                        style = MaterialTheme.typography.bodySmall,
                        fontWeight = FontWeight.Medium,
                    )
                }

                if (waiting) {
                    Text(
                        text = stringResource(R.string.device_waiting),
                        style = MaterialTheme.typography.bodySmall,
                        color = Brand.warnText(dark),
                    )
                } else if (error != null) {
                    Text(
                        text = error,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                }

                // 主操作按钮：全屏控屏
                Button(
                    onClick = if (waiting) onCancel else onConnect,
                    enabled = !connecting,
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(46.dp),
                ) {
                    if (connecting) {
                        CircularProgressIndicator(
                            Modifier.size(18.dp),
                            strokeWidth = 2.dp,
                            color = MaterialTheme.colorScheme.onPrimary,
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(stringResource(R.string.connecting))
                    } else if (waiting) {
                        Text(stringResource(R.string.cancel))
                    } else {
                        Text(stringResource(R.string.connect))
                    }
                }

                // 次级功能网格：仅观看 / 无线副屏 / 远端文件 / 远端终端
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(
                        onClick = onViewOnly,
                        enabled = !busy,
                        shape = RoundedCornerShape(10.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Outlined.Visibility, null, Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(stringResource(R.string.view_only_enter), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    if (onMonitor != null) {
                        OutlinedButton(
                            onClick = onMonitor,
                            enabled = !busy,
                            shape = RoundedCornerShape(10.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Outlined.Monitor, null, Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(stringResource(R.string.connect_second_monitor), maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }

                if (onExplorer != null || onTerminal != null) {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (onExplorer != null) {
                            OutlinedButton(
                                onClick = onExplorer,
                                shape = RoundedCornerShape(10.dp),
                                modifier = Modifier.weight(1f),
                            ) {
                                Icon(Icons.Outlined.FolderOpen, null, Modifier.size(16.dp))
                                Spacer(Modifier.width(6.dp))
                                Text(stringResource(R.string.explorer_title), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        }
                        if (onTerminal != null) {
                            OutlinedButton(
                                onClick = onTerminal,
                                shape = RoundedCornerShape(10.dp),
                                modifier = Modifier.weight(1f),
                            ) {
                                Icon(Icons.Outlined.Terminal, null, Modifier.size(16.dp))
                                Spacer(Modifier.width(6.dp))
                                Text(stringResource(R.string.terminal_title), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                }

                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(
                        onClick = onShareQr,
                        shape = RoundedCornerShape(10.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Outlined.QrCode2, null, Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(stringResource(R.string.qr_share_device), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    if (onUnlock != null) {
                        OutlinedButton(
                            onClick = onUnlock,
                            shape = RoundedCornerShape(10.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Outlined.LockOpen, null, Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(stringResource(R.string.win_unlock_title), maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }

                if (onPower != null) {
                    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        OutlinedButton(
                            onClick = { onPower("lock") },
                            shape = RoundedCornerShape(9.dp),
                            contentPadding = PaddingValues(horizontal = 6.dp, vertical = 6.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Text(stringResource(R.string.power_lock), style = MaterialTheme.typography.labelMedium, maxLines = 1)
                        }
                        OutlinedButton(
                            onClick = { onPower("sleep") },
                            shape = RoundedCornerShape(9.dp),
                            contentPadding = PaddingValues(horizontal = 6.dp, vertical = 6.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Text(stringResource(R.string.power_sleep), style = MaterialTheme.typography.labelMedium, maxLines = 1)
                        }
                        OutlinedButton(
                            onClick = { onPower("restart") },
                            shape = RoundedCornerShape(9.dp),
                            contentPadding = PaddingValues(horizontal = 6.dp, vertical = 6.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Text(stringResource(R.string.power_restart), style = MaterialTheme.typography.labelMedium, maxLines = 1)
                        }
                        OutlinedButton(
                            onClick = { onPower("shutdown") },
                            shape = RoundedCornerShape(9.dp),
                            contentPadding = PaddingValues(horizontal = 6.dp, vertical = 6.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Text(
                                stringResource(R.string.power_shutdown),
                                style = MaterialTheme.typography.labelMedium,
                                color = MaterialTheme.colorScheme.error,
                                maxLines = 1,
                            )
                        }
                    }
                }

                TextButton(
                    onClick = onDelete,
                    modifier = Modifier.align(Alignment.End),
                ) {
                    Icon(Icons.Outlined.DeleteOutline, null, Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                    Spacer(Modifier.width(4.dp))
                    Text(stringResource(R.string.delete), color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}
