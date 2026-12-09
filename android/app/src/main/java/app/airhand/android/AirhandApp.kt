package app.airhand.android

import android.app.Application
import android.app.UiModeManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.pm.PackageManager
import android.content.res.Configuration
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import app.airhand.android.controller.ControllerClient
import app.airhand.android.controller.RemoteSession
import app.airhand.android.core.CrashLog
import app.airhand.android.core.Native
import app.airhand.android.core.Updater
import app.airhand.android.data.AccountManager
import app.airhand.android.data.DeviceStore
import app.airhand.android.data.GameStore
import app.airhand.android.data.HostCodeStore
import app.airhand.android.data.PairingStore
import app.airhand.android.data.Settings
import app.airhand.android.data.SettingsStore
import app.airhand.android.data.UnlockVault
import app.airhand.android.data.WebDavSync
import app.airhand.android.host.HostService
import app.airhand.android.host.HostState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.util.concurrent.atomic.AtomicBoolean

class AirhandApp : Application() {
    lateinit var settings: SettingsStore
        private set
    lateinit var account: AccountManager
        private set
    lateinit var devices: DeviceStore
        private set
    lateinit var unlockVault: UnlockVault
        private set
    lateinit var hostCodes: HostCodeStore
        private set
    lateinit var pairing: PairingStore
        private set

    /** 游戏按键的方案（控制电脑时叠在画面上的按钮） */
    lateinit var games: GameStore
        private set
    lateinit var controller: ControllerClient
        private set
    lateinit var clipboard: Clipboard
        private set

    /** 自动更新（见 core/Update.kt） */
    lateinit var updater: Updater
        private set

    /** 原生 ScanDrop 端到端加密文件快传客户端（扫码直接接入应用内，无需跳转浏览器） */
    lateinit var scandrop: app.airhand.android.core.ScanDropClient
        private set

    /** 未远控时的轻量后台传文件管理器（按开关连接已配对电脑，不抓屏、不醒屏、断开不锁屏） */
    lateinit var backgroundTransfer: app.airhand.android.core.BackgroundTransferManager
        private set

    /** 全局常驻远端终端管理器（支持挂起后台运行与跨页面瞬时恢复） */
    lateinit var terminal: app.airhand.android.ui.LiveTerminalManager
        private set

    private val appScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var autoSyncJob: Job? = null
    private var periodicSyncJob: Job? = null
    private val autoSyncInFlight = AtomicBoolean(false)
    @Volatile private var lastForegroundSyncAtMs: Long = 0L
    @Volatile private var lastSyncedHostCode: String? = null

    private val _session = MutableStateFlow<RemoteSession?>(null)

    /** 当前的远程会话（同一时间只有一个） */
    val session: StateFlow<RemoteSession?> = _session.asStateFlow()

    private val _sessionSuspended = MutableStateFlow(false)

    /** 远控会话是否处于用户主动挂起到后台的状态（点击浮窗可瞬时恢复窗口） */
    val sessionSuspended: StateFlow<Boolean> = _sessionSuspended.asStateFlow()

    fun setSessionSuspended(suspended: Boolean) {
        _sessionSuspended.value = suspended && _session.value != null
    }

    override fun onCreate() {
        super.onCreate()
        // 最先装上：之后哪里崩了（包括加载 Rust 库）都记得下来
        CrashLog.install(this)
        instance = this
        Native.init(if (BuildConfig.DEBUG) "debug,quinn=info,rustls=info" else "info,quinn=warn")
        app.airhand.android.core.DirectNetwork.install(this)
        settings = SettingsStore(this)
        account = AccountManager(
            this,
            onAuthRevoked = { onAccountLoggedOut() },
            deviceNameProvider = { settings.deviceName() },
            onServerConfig = { srv, fp, sdUrl ->
                if (!BuildConfig.LOCK_SERVERS) {
                    val cur = settings.value
                    val nextSrv = srv.ifBlank { cur.server }
                    val nextFp = if (srv.isNotBlank() && fp.isNotBlank()) fp else cur.fingerprint
                    val nextSd = sdUrl.ifBlank { cur.scandropUrl }
                    if (nextSrv != cur.server || nextFp != cur.fingerprint || nextSd != cur.scandropUrl) {
                        updateSettings(skipAutoSync = true) {
                            it.copy(
                                server = nextSrv,
                                fingerprint = nextFp,
                                scandropUrl = nextSd,
                            )
                        }
                    }
                }
            },
        )
        unlockVault = UnlockVault(this)
        devices = DeviceStore(
            this,
            onRemoved = {
                unlockVault.remove(it)
                if (::backgroundTransfer.isInitialized) backgroundTransfer.refresh()
            },
            onCleared = {
                unlockVault.clear()
                if (::backgroundTransfer.isInitialized) backgroundTransfer.refresh()
            },
            onChanged = {
                scheduleWebDavAutoSync()
                if (::backgroundTransfer.isInitialized) backgroundTransfer.refresh()
            },
        )
        hostCodes = HostCodeStore(this)
        pairing = PairingStore(this)
        games = GameStore(this)
        controller = ControllerClient(this, settings)
        clipboard = Clipboard(this)
        updater = Updater(this, settings)
        app.airhand.android.core.TransferHistory.init(this)
        scandrop = app.airhand.android.core.ScanDropClient(this)
        backgroundTransfer = app.airhand.android.core.BackgroundTransferManager(this)
        terminal = app.airhand.android.ui.LiveTerminalManager(this)
        app.airhand.android.core.ClipFiles.cleanupDropCache(this)
        app.airhand.android.core.TransferNotification.refresh(this)

        var sessionPollJob: Job? = null
        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) {
                if (account.isAuthenticatedLocal()) {
                    controller.setForeground(true)
                    backgroundTransfer.setForeground(true)
                    if (account.enabled) {
                        val now = System.currentTimeMillis()
                        if (now - lastForegroundSyncAtMs >= 20_000L) {
                            lastForegroundSyncAtMs = now
                            scheduleWebDavAutoSync(delayMs = 600L)
                        }
                        sessionPollJob?.cancel()
                        sessionPollJob = appScope.launch {
                            while (true) {
                                if (!account.isAuthenticatedLocal()) break
                                account.verifySession()
                                delay(60_000L)
                            }
                        }
                    }
                }
            }

            override fun onStop(owner: LifecycleOwner) {
                sessionPollJob?.cancel()
                sessionPollJob = null
                controller.setForeground(false)
                backgroundTransfer.setForeground(false)
            }
        })
        if (account.isAuthenticatedLocal()) {
            if (account.enabled) {
                appScope.launch {
                    val verified = account.verifySession()
                    if (verified.loggedIn) {
                        scheduleWebDavAutoSync(delayMs = 800L)
                    }
                }
            } else if (settings.value.webdavAutoSync && settings.value.webdavUrl.isNotBlank()) {
                scheduleWebDavAutoSync(delayMs = 1500L)
            }
            refreshWebDavPeriodicSync()
        } else {
            backgroundTransfer.disconnect()
        }

        // 本机作为被控端拿到新的 6 位控制码后立即补做一次账号云同步
        appScope.launch {
            HostState.flow
                .map { it.code }
                .distinctUntilChanged()
                .collect { code ->
                    if (code.isNullOrBlank() || !account.enabled || !account.isAuthenticatedLocal()) return@collect
                    val key = "${account.state.value.userId}:$code"
                    if (key != lastSyncedHostCode) {
                        lastSyncedHostCode = key
                        scheduleWebDavAutoSync(delayMs = 800L)
                    }
                }
        }
    }

    /** 私有版登录成功后立即激活所有服务并拉取云端统一配置 */
    fun onAccountLoggedIn() {
        controller.setForeground(true)
        controller.restart()
        backgroundTransfer.setForeground(true)
        backgroundTransfer.refresh()
        app.airhand.android.core.TransferNotification.refresh(this)
        scheduleWebDavAutoSync(delayMs = 400L)
        refreshWebDavPeriodicSync()
    }

    /** 退出登录或被移出白名单后立即停止所有远程控制、被控共享、后台快传与 ScanDrop 服务 */
    fun onAccountLoggedOut() {
        autoSyncJob?.cancel()
        periodicSyncJob?.cancel()
        lastSyncedHostCode = null
        lastForegroundSyncAtMs = 0L
        endSession()
        if (::terminal.isInitialized) terminal.close()
        backgroundTransfer.disconnect()
        HostService.stop(this)
        scandrop.disconnect()
        controller.setForeground(false)
        app.airhand.android.core.TransferNotification.refresh(this)
    }

    private fun canCloudSync(s: Settings): Boolean =
        if (account.enabled) s.webdavAutoSync && account.isAuthenticatedLocal()
        else s.webdavAutoSync && s.webdavUrl.isNotBlank()

    /** 按当前配置刷新周期定时同步协程（周期 <= 0 或关闭自动同步时停止） */
    fun refreshWebDavPeriodicSync() {
        periodicSyncJob?.cancel()
        periodicSyncJob = null
        val s = settings.value
        if (!canCloudSync(s) || s.webdavAutoSyncIntervalMin <= 0) return
        val effMin = if (account.enabled) minOf(s.webdavAutoSyncIntervalMin, 2).coerceAtLeast(1) else s.webdavAutoSyncIntervalMin.coerceAtLeast(1)
        val intervalMs = effMin * 60_000L
        periodicSyncJob = appScope.launch {
            while (isActive) {
                delay(intervalMs)
                runWebDavAutoSyncNow()
            }
        }
    }

    private fun runWebDavAutoSyncNow(pushLocalSettings: Boolean = false) {
        val cur = settings.value
        if (!canCloudSync(cur)) return
        if (!autoSyncInFlight.compareAndSet(false, true)) return
        try {
            WebDavSync.pullOrSync(
                app = this@AirhandApp,
                selection = WebDavSync.Selection(
                    sourceProfile = if (account.enabled) WebDavSync.SOURCE_ALL else cur.webdavSourceProfile,
                    syncDevices = cur.webdavSyncDevices,
                    syncServer = if (account.enabled || BuildConfig.LOCK_SERVERS) false else cur.webdavSyncServer,
                    syncSettings = cur.webdavSyncSettings,
                ),
                uploadAfterMerge = true,
                pushLocalSettings = pushLocalSettings,
            )
        } finally {
            autoSyncInFlight.set(false)
        }
    }

    /** 开启自动同步后，在启动或配置/设备列表变更时防抖合并同步 */
    fun scheduleWebDavAutoSync(delayMs: Long = 3500L, pushLocalSettings: Boolean = false) {
        val s = settings.value
        if (!canCloudSync(s)) return
        autoSyncJob?.cancel()
        autoSyncJob = appScope.launch {
            delay(delayMs)
            runWebDavAutoSyncNow(pushLocalSettings = pushLocalSettings)
        }
    }

    /**
     * 连接一台设备（之前的会话会先关掉）。`pairing`：用户输入的配对码（对方要求配对，或者对方的身份变了、
     * 要重新配对：配对码认的就是对方，连上之后记下对方现在的公钥）
     */
    fun startSession(
        code: String,
        viewOnly: Boolean,
        pairing: String? = null,
        monitorMode: Boolean = false,
        initialExtend: app.airhand.android.core.VirtualDisplaySpec? = null,
    ): RemoteSession {
        android.util.Log.i(
            "airhand",
            "connecting to $code${if (monitorMode) " (second monitor)" else if (viewOnly) " (view only)" else ""}",
        )
        backgroundTransfer.onRemoteSessionStarted()
        _sessionSuspended.value = false
        _session.value?.close()
        val saved = devices.get(code)
        val s = RemoteSession(
            this,
            code,
            saved?.resume,
            initialViewOnly = viewOnly || monitorMode,
            hostKey = saved?.hostKey,
            pairing = pairing,
            monitorMode = monitorMode,
            initialExtend = initialExtend,
        )
        _session.value = s
        appScope.launch {
            s.phase.collect {
                app.airhand.android.core.TransferNotification.refresh(this@AirhandApp)
            }
        }
        s.start()
        return s
    }

    /**
     * 零中转直连一台设备（局域网 IP / Tailscale IP 或 *.ts.net 域名）。
     */
    fun startDirectSession(
        addr: String,
        viewOnly: Boolean = false,
        hostKey: String? = null,
        pairing: String? = null,
        monitorMode: Boolean = false,
        initialExtend: app.airhand.android.core.VirtualDisplaySpec? = null,
    ): RemoteSession {
        android.util.Log.i(
            "airhand",
            "direct connecting to $addr${if (monitorMode) " (second monitor)" else if (viewOnly) " (view only)" else ""}",
        )
        backgroundTransfer.onRemoteSessionStarted()
        _sessionSuspended.value = false
        _session.value?.close()
        val s = RemoteSession(
            this,
            code = addr,
            resume = null,
            initialViewOnly = viewOnly || monitorMode,
            hostKey = hostKey,
            pairing = pairing,
            monitorMode = monitorMode,
            initialExtend = initialExtend,
            directAddr = addr,
        )
        _session.value = s
        appScope.launch {
            s.phase.collect {
                app.airhand.android.core.TransferNotification.refresh(this@AirhandApp)
            }
        }
        s.start()
        return s
    }

    fun endSession(s: RemoteSession? = _session.value) {
        s?.close()
        if (s != null && _session.value === s) {
            _sessionSuspended.value = false
            _session.value = null
            app.airhand.android.core.TransferNotification.refresh(this)
            backgroundTransfer.refresh()
        }
    }

    /**
     * 从设备列表直接向远端 Windows 主机发送电源控制命令（lock / sleep / restart / shutdown）：
     * - 若当前已有对应设备的活跃远控会话，直接复用发送；
     * - 否则建立一次性轻量 transferOnly 加密控制通道（不拉流、不亮屏），发完后短暂等待并关闭。
     */
    suspend fun sendRemotePower(d: app.airhand.android.data.SavedDevice, action: String): Result<Unit> =
        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
            val cur = _session.value
            val sameLive = cur != null &&
                cur.phase.value == RemoteSession.Phase.Live &&
                (cur.code == d.code || (d.hostKey != null && cur.hostKey.equals(d.hostKey, ignoreCase = true)))
            if (sameLive) {
                return@withContext if (cur!!.sendPower(action)) Result.success(Unit)
                else Result.failure(IllegalStateException("send failed"))
            }
            val direct = d.code.takeIf { it.contains(':') }
            val temp = RemoteSession(
                this@AirhandApp,
                code = d.code,
                resume = d.resume,
                initialViewOnly = false,
                hostKey = d.hostKey,
                directAddr = direct,
                transferOnly = true,
            )
            try {
                temp.start()
                val deadline = android.os.SystemClock.elapsedRealtime() + 12_000L
                while (android.os.SystemClock.elapsedRealtime() < deadline) {
                    when (val p = temp.phase.value) {
                        RemoteSession.Phase.Live -> {
                            val ok = temp.sendPower(action)
                            kotlinx.coroutines.delay(400L)
                            return@withContext if (ok) Result.success(Unit)
                            else Result.failure(IllegalStateException("send failed"))
                        }
                        is RemoteSession.Phase.Failed -> {
                            return@withContext Result.failure(IllegalStateException(app.airhand.android.ui.Messages.problem(this@AirhandApp, p.reason)))
                        }
                        is RemoteSession.Phase.Ended -> {
                            return@withContext Result.failure(IllegalStateException(app.airhand.android.ui.Messages.problem(this@AirhandApp, p.reason)))
                        }
                        is RemoteSession.Phase.WaitingHost -> {
                            return@withContext Result.failure(IllegalStateException(getString(R.string.device_waiting)))
                        }
                        RemoteSession.Phase.Closed -> {
                            return@withContext Result.failure(IllegalStateException("closed"))
                        }
                        else -> kotlinx.coroutines.delay(80L)
                    }
                }
                Result.failure(IllegalStateException("timeout"))
            } finally {
                temp.close()
            }
        }

    /** 忘掉配对过的控制端：在共享就交给 Rust（它改完发回来再保存），没在共享就直接改保存的 */
    fun forgetPaired() {
        if (!HostService.forgetPaired()) pairing.forget()
    }

    /** 忘掉指定的单个已配对控制端：不影响其他已配对设备，也不更换配对码 */
    fun forgetPairedOne(key: String) {
        if (!HostService.forgetPairedOne(key)) pairing.forgetOne(key)
    }

    /** 设置或关闭 6 位永久连接码：在共享就交给 Rust，没在共享就直接改保存的 */
    fun setPermanentPairingCode(code: String?) {
        if (!HostService.setPermanentPairingCode(code)) pairing.setPermanentCode(code)
    }

    /** 随机生成一个新的 6 位永久连接码 */
    fun newPermanentPairingCode() {
        if (!HostService.newPermanentPairingCode()) pairing.newPermanentCode()
    }

    /** 改设置。服务器、证书指纹、本机名称变了要重新连接（清掉第一次连接时记下的指纹也算） */
    fun updateSettings(f: (Settings) -> Settings) = updateSettings(skipAutoSync = false, f = f)

    fun updateSettings(skipAutoSync: Boolean, f: (Settings) -> Settings) {
        val old = settings.value
        settings.update(f)
        val now = settings.value
        if (old.updateChannel != now.updateChannel) updater.channelChanged()
        if (!old.checkUpdates && now.checkUpdates) updater.autoCheck()
        val trustReset = old.trustedFp.isNotEmpty() && now.trustedFp.isEmpty()
        if (old.server != now.server || old.fingerprint != now.fingerprint || old.deviceName != now.deviceName || trustReset) {
            endSession()
            backgroundTransfer.disconnect()
            controller.restart()
            HostService.restartIfRunning(this)
            backgroundTransfer.refresh()
        } else if (old.quickTransferBackground != now.quickTransferBackground ||
            old.quickTransferTargetCode != now.quickTransferTargetCode
        ) {
            backgroundTransfer.refresh()
            app.airhand.android.core.TransferNotification.refresh(this)
        }
        if (old.transferNotificationPinned != now.transferNotificationPinned) {
            app.airhand.android.core.TransferNotification.refresh(this)
        }
        if (old.webdavAutoSync != now.webdavAutoSync ||
            old.webdavAutoSyncIntervalMin != now.webdavAutoSyncIntervalMin ||
            old.webdavUrl != now.webdavUrl
        ) {
            refreshWebDavPeriodicSync()
        }
        if (!skipAutoSync && old != now && canCloudSync(now)) {
            // 仅更新时间/缓存字段变更不重复触发同步；本地修改设置后以本地新值为准推送，绝不用云端旧设置回滚
            val onlySyncMeta = old.copy(
                webdavLastSyncAt = now.webdavLastSyncAt,
                cachedPeerDirectAddrs = now.cachedPeerDirectAddrs,
            ) == now
            if (!onlySyncMeta) scheduleWebDavAutoSync(pushLocalSettings = true)
        }
    }

    companion object {
        lateinit var instance: AirhandApp
            private set

        /** 是不是电视（Android TV / Google TV / 电视盒子） */
        fun isTv(context: Context): Boolean {
            val ui = context.getSystemService(Context.UI_MODE_SERVICE) as UiModeManager
            if (ui.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION) return true
            return context.packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)
        }
    }
}

/** 本机剪贴板（Android 10 起只有在前台时才读得到） */
class Clipboard(context: Context) {
    private val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager

    fun read(): String? = runCatching {
        cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString()
    }.getOrNull()

    fun write(text: String, label: String = "Airhand") {
        runCatching { cm.setPrimaryClip(ClipData.newPlainText(label, text)) }
    }

    fun observeChanges(onChanged: () -> Unit): ClipboardManager.OnPrimaryClipChangedListener {
        val listener = ClipboardManager.OnPrimaryClipChangedListener { onChanged() }
        runCatching { cm.addPrimaryClipChangedListener(listener) }
        return listener
    }

    fun removeObserver(listener: ClipboardManager.OnPrimaryClipChangedListener) {
        runCatching { cm.removePrimaryClipChangedListener(listener) }
    }
}
