package app.airhand.android.ui

import android.content.Intent
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ScreenShare
import androidx.compose.material.icons.automirrored.outlined.ScreenShare
import androidx.compose.material.icons.filled.Bolt
import androidx.compose.material.icons.filled.Devices
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.outlined.Bolt
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.airhand.android.AirhandApp
import app.airhand.android.BuildConfig
import app.airhand.android.R
import app.airhand.android.controller.RemoteSession
import app.airhand.android.core.AirhandInvite
import app.airhand.android.core.CrashLog
import app.airhand.android.core.QrInvite
import app.airhand.android.core.UpdateState
import app.airhand.android.host.HostState
import app.airhand.android.ui.phone.ConnectTab
import app.airhand.android.ui.phone.SettingsTab
import app.airhand.android.ui.phone.ShareTab
import app.airhand.android.ui.phone.TransferTab
import app.airhand.android.ui.session.SessionActivity
import app.airhand.android.ui.theme.AirhandTheme
import app.airhand.android.ui.theme.Brand
import app.airhand.android.ui.theme.resolveDarkTheme
import app.airhand.android.ui.tv.TvActivity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * 手机 / 平板主界面（4 个清晰职责分离页签）：
 * * **远程**：连接控制码、无线副屏、常用设备列表；
 * * **传文件**：原生 ScanDrop 扫码快传（不跳浏览器）、远控直连状态、可点击打开的持久化传输记录；
 * * **共享**：被控端控制码、配对分享与系统权限；
 * * **设置**：5 大规整分类设置。
 */
class MainActivity : ComponentActivity() {
    private val tab = mutableIntStateOf(TAB_CONNECT)
    private val pendingAuthQr = mutableStateOf<String?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (AirhandApp.isTv(this)) {
            startActivity(Intent(this, TvActivity::class.java))
            finish()
            return
        }
        if (savedInstanceState != null) {
            tab.intValue = savedInstanceState.getInt(EXTRA_TAB, TAB_CONNECT)
        } else intent?.let {
            tab.intValue = it.getIntExtra(EXTRA_TAB, tab.intValue)
            handleInviteIntent(it)
        }
        AirhandApp.instance.updater.observeInstallation(this)
        enableEdgeToEdge()
        setContent {
            val settings by AirhandApp.instance.settings.flow.collectAsState()
            val account by AirhandApp.instance.account.state.collectAsState()
            AirhandTheme(dark = resolveDarkTheme(settings.themeMode)) {
                FullScreenToolOverlayHost {
                    if (account.enabled && !account.loggedIn) {
                        AuthScreen(
                            onAuthenticated = {},
                        )
                    } else {
                        PhoneHome(
                            tab = tab.intValue,
                            onTab = { tab.intValue = it },
                            pendingAuthQrId = pendingAuthQr.value,
                            onRequestAuthQr = { pendingAuthQr.value = it },
                            onClearAuthQr = { pendingAuthQr.value = null },
                        )
                    }
                }
            }
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putInt(EXTRA_TAB, tab.intValue)
        super.onSaveInstanceState(outState)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (intent.hasExtra(EXTRA_TAB)) tab.intValue = intent.getIntExtra(EXTRA_TAB, TAB_CONNECT)
        handleInviteIntent(intent)
    }

    private fun handleInviteIntent(intent: Intent) {
        val raw = intent.dataString ?: return
        val inv = QrInvite.parse(raw) ?: return
        if (!AirhandApp.instance.account.isAuthenticatedLocal()) {
            Toast.makeText(this, R.string.auth_login_required_toast, Toast.LENGTH_SHORT).show()
            return
        }
        val err = applyAirhandInvite(
            context = this,
            invite = inv,
            onSwitchTab = { tab.intValue = it },
            onMessage = { msg -> Toast.makeText(this, msg, Toast.LENGTH_SHORT).show() },
            onAuthQr = { pendingAuthQr.value = it },
        )
        if (err != null) {
            Toast.makeText(this, err, Toast.LENGTH_SHORT).show()
        }
    }

    companion object {
        const val EXTRA_TAB = "tab"
        const val TAB_CONNECT = 0
        const val TAB_DEVICES = 1
        const val TAB_TRANSFER = 2
        const val TAB_SHARE = 3
        const val TAB_SETTINGS = 4
    }
}

/**
 * 全应用统一二维码/配置码导入处理：
 * * ScanDrop 房间码直接写入手机端并接入内置客户端（不再跳转外部浏览器）；
 * * 同时自动保存 ScanDrop 服务地址，后续可直接创建房间。
 */
fun applyAirhandInvite(
    context: android.content.Context,
    invite: AirhandInvite,
    onSwitchTab: (Int) -> Unit,
    onMessage: (String) -> Unit,
    onAuthQr: (String) -> Unit = {},
): String? {
    val app = AirhandApp.instance
    val privateLocked = BuildConfig.LOCK_SERVERS || BuildConfig.AUTH_URL.isNotBlank()
    return when (invite) {
        is AirhandInvite.AuthQr -> {
            onAuthQr(invite.qrId)
            null
        }
        is AirhandInvite.Server -> {
            if (privateLocked) {
                return context.getString(R.string.qr_invalid)
            }
            app.updateSettings {
                it.copy(server = invite.addr, fingerprint = invite.fp, trustedServer = "", trustedFp = "")
            }
            onMessage(context.getString(R.string.qr_server_imported))
            null
        }
        is AirhandInvite.Device -> {
            if (!privateLocked && !invite.server.isNullOrBlank() && invite.server != app.settings.value.server) {
                app.updateSettings {
                    it.copy(
                        server = invite.server,
                        fingerprint = invite.fp ?: "",
                        trustedServer = "",
                        trustedFp = "",
                    )
                }
            }
            var joinedDrop = false
            if (!invite.sdRoom.isNullOrBlank() && !invite.sdKey.isNullOrBlank()) {
                val dropErr = app.scandrop.joinRoomByCredentials(invite.sdRoom, invite.sdKey)
                joinedDrop = dropErr == null
            }
            onSwitchTab(MainActivity.TAB_CONNECT)
            app.startSession(invite.code, viewOnly = false, pairing = invite.pairing)
            if (joinedDrop) {
                onMessage(context.getString(R.string.qr_unified_paired_notice))
            }
            null
        }
        is AirhandInvite.WebDav -> {
            if (privateLocked) {
                return context.getString(R.string.qr_invalid)
            }
            app.updateSettings(skipAutoSync = true) {
                it.copy(
                    webdavUrl = invite.url,
                    webdavUser = invite.username ?: it.webdavUser,
                    webdavPassword = invite.password ?: it.webdavPassword,
                    webdavRemoteFile = invite.remoteFile ?: it.webdavRemoteFile,
                )
            }
            onMessage(context.getString(R.string.qr_webdav_imported))
            null
        }
        is AirhandInvite.ScanDropServer -> {
            if (privateLocked) {
                return context.getString(R.string.qr_invalid)
            }
            app.updateSettings(skipAutoSync = true) { it.copy(scandropUrl = invite.url) }
            onMessage(context.getString(R.string.qr_scandrop_imported))
            onSwitchTab(MainActivity.TAB_TRANSFER)
            null
        }
        is AirhandInvite.ScanDropRoom -> {
            app.scandrop.joinScannedRoom(invite) { error ->
                if (error != null) {
                    onMessage(error)
                } else {
                    onMessage(context.getString(R.string.scandrop_joined_notice, invite.roomId))
                    onSwitchTab(MainActivity.TAB_TRANSFER)
                }
            }
            null
        }
    }
}

@Composable
private fun TabLabel(label: Int, shortLabel: Int = label, selected: Boolean = false) {
    val config = LocalConfiguration.current
    val compact = compactPhoneLayout()
    val fullText = stringResource(label)
    Text(
        if (compact) stringResource(shortLabel) else fullText,
        fontSize = if (compact && config.fontScale > 1.15f) 11.sp else 11.5.sp,
        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
        maxLines = 1,
        modifier = Modifier.clearAndSetSemantics { contentDescription = fullText },
    )
}

@Composable
private fun PhoneHome(
    tab: Int,
    onTab: (Int) -> Unit,
    pendingAuthQrId: String?,
    onRequestAuthQr: (String) -> Unit,
    onClearAuthQr: () -> Unit,
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }
    val host by HostState.flow.collectAsState()
    val dropState by app.scandrop.state.collectAsState()
    val session by app.session.collectAsState()

    val handleInvite: (AirhandInvite) -> String? = remember(ctx, onTab, snackbar, scope, onRequestAuthQr) {
        { inv ->
            applyAirhandInvite(
                context = ctx,
                invite = inv,
                onSwitchTab = onTab,
                onMessage = { msg -> scope.launch { snackbar.showSnackbar(msg) } },
                onAuthQr = onRequestAuthQr,
            )
        }
    }

    if (!pendingAuthQrId.isNullOrBlank()) {
        AuthQrConfirmDialog(
            qrId = pendingAuthQrId,
            onResult = { msg -> scope.launch { snackbar.showSnackbar(msg) } },
            onDismiss = onClearAuthQr,
        )
    }

    // 连上了（或者在等对方上线时对方上线了）：打开远程画面（若用户主动挂起后台则不自动抢回前台）
    LaunchedEffect(session) {
        val s = session ?: return@LaunchedEffect
        var opened = app.sessionSuspended.value
        s.phase.collect { p ->
            if (p is RemoteSession.Phase.Live && !opened && !app.sessionSuspended.value) {
                opened = true
                ctx.startActivity(Intent(ctx, SessionActivity::class.java))
            }
        }
    }

    // 自动检查更新（打开了的话，最多 6 小时一次）
    LaunchedEffect(Unit) {
        app.updater.autoCheck()
        app.updater.state.collect { st ->
            if (st is UpdateState.Available && app.updater.announce(st.release)) {
                val r = snackbar.showSnackbar(
                    ctx.getString(R.string.update_found, st.release.version),
                    ctx.getString(R.string.update_now),
                    withDismissAction = true,
                    duration = SnackbarDuration.Long,
                )
                if (r == SnackbarResult.ActionPerformed) app.updater.install(ctx)
            }
        }
    }

    // 之前意外退出过：提示查看崩溃日志
    LaunchedEffect(Unit) {
        CrashLog.unseen.first { it }
        withContext(Dispatchers.IO) { CrashLog.markSeen() }
        val r = snackbar.showSnackbar(
            ctx.getString(R.string.crash_log_notice),
            ctx.getString(R.string.crash_log_view),
            withDismissAction = true,
            duration = SnackbarDuration.Long,
        )
        if (r == SnackbarResult.ActionPerformed) onTab(MainActivity.TAB_SETTINGS)
    }

    Scaffold(
        snackbarHost = { SnackbarHost(snackbar) },
        bottomBar = {
            val navColors = NavigationBarItemDefaults.colors(
                selectedIconColor = MaterialTheme.colorScheme.primary,
                selectedTextColor = MaterialTheme.colorScheme.primary,
                indicatorColor = MaterialTheme.colorScheme.primary.copy(alpha = 0.13f),
                unselectedIconColor = MaterialTheme.colorScheme.onSurfaceVariant,
                unselectedTextColor = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            NavigationBar(containerColor = MaterialTheme.colorScheme.surfaceContainer, tonalElevation = 0.dp) {
                    NavigationBarItem(
                        selected = tab == MainActivity.TAB_CONNECT,
                        onClick = { onTab(MainActivity.TAB_CONNECT) },
                        colors = navColors,
                        icon = { Icon(if (tab == MainActivity.TAB_CONNECT) Icons.Filled.Bolt else Icons.Outlined.Bolt, null) },
                        label = { TabLabel(R.string.tab_connect, R.string.tab_home_short, tab == MainActivity.TAB_CONNECT) },
                    )
                    NavigationBarItem(
                        selected = tab == MainActivity.TAB_DEVICES,
                        onClick = { onTab(MainActivity.TAB_DEVICES) },
                        colors = navColors,
                        icon = { Icon(if (tab == MainActivity.TAB_DEVICES) Icons.Filled.Devices else Icons.Outlined.Devices, null) },
                        label = { TabLabel(R.string.tab_devices, R.string.tab_devices_short, tab == MainActivity.TAB_DEVICES) },
                    )
                    NavigationBarItem(
                        selected = tab == MainActivity.TAB_TRANSFER,
                        onClick = { onTab(MainActivity.TAB_TRANSFER) },
                        colors = navColors,
                        icon = {
                            BadgedBox(badge = { if (dropState.connected) Badge(containerColor = Brand.good) }) {
                                Icon(if (tab == MainActivity.TAB_TRANSFER) Icons.Filled.Folder else Icons.Outlined.Folder, null)
                            }
                        },
                        label = { TabLabel(R.string.tab_transfer, R.string.transfer_files, tab == MainActivity.TAB_TRANSFER) },
                    )
                    NavigationBarItem(
                        selected = tab == MainActivity.TAB_SHARE,
                        onClick = { onTab(MainActivity.TAB_SHARE) },
                        colors = navColors,
                        icon = {
                            BadgedBox(badge = { if (host.running) Badge(containerColor = Brand.good) }) {
                                @Suppress("DEPRECATION")
                                Icon(
                                    if (tab == MainActivity.TAB_SHARE) Icons.AutoMirrored.Filled.ScreenShare
                                    else Icons.AutoMirrored.Outlined.ScreenShare,
                                    null,
                                )
                            }
                        },
                        label = { TabLabel(R.string.tab_share, selected = tab == MainActivity.TAB_SHARE) },
                    )
                    NavigationBarItem(
                        selected = tab == MainActivity.TAB_SETTINGS,
                        onClick = { onTab(MainActivity.TAB_SETTINGS) },
                        colors = navColors,
                        icon = { Icon(if (tab == MainActivity.TAB_SETTINGS) Icons.Filled.Settings else Icons.Outlined.Settings, null) },
                        label = { TabLabel(R.string.tab_settings, R.string.tab_settings_short, tab == MainActivity.TAB_SETTINGS) },
                    )
                }
        },
    ) { padding ->
        val m = Modifier.padding(padding)
        AnimatedContent(
            targetState = tab,
            transitionSpec = {
                val forward = targetState > initialState
                val enterSlide = slideInHorizontally(tween(260, easing = FastOutSlowInEasing)) {
                    if (forward) it / 10 else -it / 10
                }
                val exitSlide = slideOutHorizontally(tween(180, easing = FastOutSlowInEasing)) {
                    if (forward) -it / 12 else it / 12
                }
                (enterSlide + fadeIn(tween(240, easing = FastOutSlowInEasing)))
                    .togetherWith(exitSlide + fadeOut(tween(150, easing = FastOutSlowInEasing)))
            },
            label = "homeTabSharedAxis",
        ) { activeTab ->
            when (activeTab) {
                MainActivity.TAB_DEVICES -> ConnectTab(
                    modifier = m,
                    snackbar = snackbar,
                    onOpenSettings = { onTab(MainActivity.TAB_SETTINGS) },
                    onScannedInvite = handleInvite,
                    devicesOnly = true,
                    onOpenDevices = { onTab(MainActivity.TAB_DEVICES) },
                )
                MainActivity.TAB_TRANSFER -> TransferTab(
                    modifier = m,
                    snackbar = snackbar,
                    onOpenSettings = { onTab(MainActivity.TAB_SETTINGS) },
                    onScannedInvite = handleInvite,
                )
                MainActivity.TAB_SHARE -> ShareTab(m, snackbar)
                MainActivity.TAB_SETTINGS -> SettingsTab(m, snackbar, onScannedInvite = handleInvite)
                else -> ConnectTab(
                    modifier = m,
                    snackbar = snackbar,
                    onOpenSettings = { onTab(MainActivity.TAB_SETTINGS) },
                    onScannedInvite = handleInvite,
                    devicesOnly = false,
                    onOpenDevices = { onTab(MainActivity.TAB_DEVICES) },
                )
            }
        }
    }
}
