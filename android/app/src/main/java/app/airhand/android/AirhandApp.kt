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
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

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

    /** 全局多标签 SSH 终端管理器（支持 Tailscale / 局域网 / 公网 Linux 主机并发连接与后台保活） */
    lateinit var ssh: app.airhand.android.ui.SshTerminalManager
        private set

    /** 设备列表在线状态与加密缩略图预载管理器 */
    lateinit var devicePreviews: app.airhand.android.core.DevicePreviewManager
        private set

    private val appScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var autoSyncJob: Job? = null
    private var periodicSyncJob: Job? = null
    private var accountSyncWatchJob: Job? = null
    private val syncWake = MutableStateFlow(Any())
    private var sessionPollJob: Job? = null
    @Volatile private var inForeground = false
    private val scheduleLock = Any()

    private val _sessions = MutableStateFlow<List<RemoteSession>>(emptyList())

    /** 同时保持连接的全部远程桌面会话列表（支持单台手机同时连接多台电脑并随时切换/挂起） */
    val sessions: StateFlow<List<RemoteSession>> = _sessions.asStateFlow()

    private val _session = MutableStateFlow<RemoteSession?>(null)

    /** 当前聚焦的远程会话 */
    val session: StateFlow<RemoteSession?> = _session.asStateFlow()

    private val _sessionSuspended = MutableStateFlow(false)

    /** 当前远程会话是否处于挂起到后台的状态（点击浮窗可瞬时恢复或切换任意一台） */
    val sessionSuspended: StateFlow<Boolean> = _sessionSuspended.asStateFlow()

    fun setSessionSuspended(suspended: Boolean) {
        _sessionSuspended.value = suspended && _session.value != null
    }

    /** 切换前台聚焦的远程桌面会话（其余已连接会话自动保持后台低功耗保活） */
    fun focusSession(target: RemoteSession) {
        for (other in _sessions.value) {
            if (other !== target) other.setBackground(true)
        }
        _session.value = target
        _sessionSuspended.value = false
        target.setBackground(false)
    }

    override fun onCreate() {
        super.onCreate()
        // 最先装上：之后哪里崩了（包括加载 Rust 库）都记得下来
        CrashLog.install(this)
        instance = this
        Native.init(if (BuildConfig.DEBUG) "debug,quinn=info,rustls=info" else "info,quinn=warn")
        if (BuildConfig.AUTH_URL.isNotBlank()) Native.setAccountLease(null, 0L)
        app.airhand.android.core.DirectNetwork.install(this) {
            syncWake.value = Any()
            if (::controller.isInitialized) controller.onPhysicalNetworkChanged()
            HostService.onPhysicalNetworkChanged()
            for (s in _sessions.value) {
                s.onNetworkChanged()
            }
        }
        account = AccountManager(
            this,
            onAccountChanged = { userId -> onAccountChanged(userId) },
            deviceNameProvider = { settings.deviceName() },
        )
        val activeUserId = account.state.value.userId.takeIf { account.state.value.loggedIn }
        settings = SettingsStore(this, accountScoped = account.enabled, initialUserId = activeUserId)
        unlockVault = UnlockVault(this, accountScoped = account.enabled, initialUserId = activeUserId)
        devices = DeviceStore(
            this,
            accountScoped = account.enabled,
            initialUserId = activeUserId,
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
        controller = ControllerClient(this, settings) { account.currentToken() }
        clipboard = Clipboard(this)
        updater = Updater(this, settings)
        app.airhand.android.core.TransferHistory.init(this)
        scandrop = app.airhand.android.core.ScanDropClient(this)
        backgroundTransfer = app.airhand.android.core.BackgroundTransferManager(this)
        terminal = app.airhand.android.ui.LiveTerminalManager(this)
        ssh = app.airhand.android.ui.SshTerminalManager(this)
        devicePreviews = app.airhand.android.core.DevicePreviewManager(this)
        app.airhand.android.core.ClipFiles.cleanupDropCache(this)
        app.airhand.android.core.TransferNotification.refresh(this)
        if (account.enabled) {
            startLeaseRefreshBridge()
        }

        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) {
                inForeground = true
                syncWake.value = Any()
                if (account.isAuthenticatedLocal()) {
                    controller.setForeground(true)
                    backgroundTransfer.setForeground(true)
                }
                startAccountVerification()
            }

            override fun onStop(owner: LifecycleOwner) {
                inForeground = false
                controller.setForeground(false)
                backgroundTransfer.setForeground(false)
            }
        })
        if (account.isAuthenticatedLocal()) {
            if (account.enabled) {
                startAccountSyncWatch()
            } else if (settings.value.webdavAutoSync && settings.value.webdavUrl.isNotBlank()) {
                scheduleWebDavAutoSync(delayMs = 1500L)
            }
            refreshWebDavPeriodicSync()
        } else {
            backgroundTransfer.disconnect()
        }
    }

    private fun startLeaseRefreshBridge() {
        appScope.launch(Dispatchers.IO) {
            while (isActive) {
                val requested = runCatching { Native.awaitLeaseRefreshRequest(30_000) }.getOrDefault(false)
                if (requested && account.enabled && account.isAuthenticatedLocal()) {
                    runCatching { account.verifySession() }
                }
            }
        }
    }

    private fun startAccountVerification() {
        if (!account.enabled || !account.state.value.loggedIn) return
        sessionPollJob?.cancel()
        val scope = account.syncScope
        sessionPollJob = appScope.launch {
            while (isActive && account.syncScope === scope) {
                if (inForeground || HostState.value.running || sessions.value.isNotEmpty()) {
                    val verified = account.verifySession()
                    if (!isActive || account.syncScope !== scope || !verified.loggedIn) break
                    if (!verified.offlineGrace) scandrop.refreshAccountRoom()
                }
                delay(40_000L)
            }
        }
    }

    /** 私有版登录成功后立即激活所有服务并拉取云端统一配置 */
    fun onAccountLoggedIn() {
        startAccountVerification()
        controller.setForeground(true)
        controller.restart()
        backgroundTransfer.setForeground(true)
        backgroundTransfer.refresh()
        app.airhand.android.core.TransferNotification.refresh(this)
        refreshWebDavPeriodicSync()
        startAccountSyncWatch()
    }

    /** Stop the previous account's work, then switch every account-owned local store together. */
    private fun onAccountChanged(userId: String?) {
        onAccountLoggedOut()
        if (::settings.isInitialized) settings.switchAccount(userId)
        if (::devices.isInitialized) devices.switchAccount(userId)
        if (::unlockVault.isInitialized) unlockVault.switchAccount(userId)
        if (::ssh.isInitialized) ssh.switchAccount(userId)
    }

    /** 退出登录或被移出白名单后立即停止所有远程控制、被控共享、后台快传与 ScanDrop 服务 */
    private fun onAccountLoggedOut() {
        sessionPollJob?.cancel()
        synchronized(scheduleLock) {
            autoSyncJob?.cancel()
        }
        periodicSyncJob?.cancel()
        accountSyncWatchJob?.cancel()
        accountSyncWatchJob = null
        endAllSessions()
        if (::terminal.isInitialized) terminal.close()
        if (::ssh.isInitialized) ssh.closeAll()
        if (::devicePreviews.isInitialized) devicePreviews.clear()
        backgroundTransfer.disconnect()
        HostService.stop(this)
        scandrop.disconnect()
        controller.clearRelayToken()
        controller.setForeground(false)
        app.airhand.android.core.TransferNotification.refresh(this)
    }

    /** Keep Android and desktop clients in sync when another authenticated device changes the account repo. */
    private fun startAccountSyncWatch() {
        accountSyncWatchJob?.cancel()
        if (!account.enabled || !account.isAuthenticatedLocal()) return
        val scope = account.syncScope
        accountSyncWatchJob = appScope.launch {
            var revision: String? = null
            var profileRevisions: Map<String, String> = emptyMap()
            var retryMs = 2_500L
            suspend fun retry(wake: Any) {
                // Resume immediately on a route change or foreground event,
                // including one that arrived while the request was in flight.
                val woke = kotlinx.coroutines.withTimeoutOrNull(retryMs) {
                    syncWake.first { it !== wake }
                }
                retryMs = if (woke != null) 2_500L else (retryMs * 2).coerceAtMost(60_000L)
            }
            while (isActive && account.syncScope === scope) {
                val wake = syncWake.value
                val started = android.os.SystemClock.elapsedRealtime()
                val result = account.watchRepoChange(revision)
                if (!isActive || account.syncScope !== scope) break
                if (result.isFailure) {
                    retry(wake)
                    continue
                }
                val snapshot = result.getOrThrow()
                if (snapshot.revision == revision) {
                    retryMs = 2_500L
                    if (android.os.SystemClock.elapsedRealtime() - started < 1_000L) delay(1_000L)
                    continue
                }
                val ownProfileId = settings.value.webdavProfileId
                val remoteChanged = (snapshot.profileRevisions.keys + profileRevisions.keys).any { id ->
                    id != ownProfileId && profileRevisions[id] != snapshot.profileRevisions[id]
                }
                val initial = revision == null
                if (initial || (snapshot.revision != revision && remoteChanged && snapshot.revision != "\"missing\"")) {
                    if (!runWebDavAutoSyncNow(scope, upload = initial)) {
                        retry(wake)
                        continue
                    }
                }
                retryMs = 2_500L
                revision = snapshot.revision
                profileRevisions = snapshot.profileRevisions
            }
        }
    }

    private fun canCloudSync(s: Settings): Boolean =
        if (account.enabled) account.isAuthenticatedLocal()
        else s.webdavAutoSync && s.webdavUrl.isNotBlank()

    /** 按当前配置刷新周期定时同步协程（周期 <= 0 或关闭自动同步时停止） */
    fun refreshWebDavPeriodicSync() {
        periodicSyncJob?.cancel()
        periodicSyncJob = null
        val s = settings.value
        if (!canCloudSync(s) || s.webdavAutoSyncIntervalMin <= 0) return
        val intervalMs = s.webdavAutoSyncIntervalMin.coerceAtLeast(1) * 60_000L
        val scope = account.syncScope
        periodicSyncJob = appScope.launch {
            while (isActive && account.syncScope === scope) {
                delay(intervalMs)
                runWebDavAutoSyncNow(scope)
            }
        }
    }

    private fun runWebDavAutoSyncNow(scope: Any, upload: Boolean = true): Boolean {
        val cur = settings.value
        if (account.syncScope !== scope || !canCloudSync(cur)) return false
        if (account.enabled && !cur.webdavSyncDevices && !cur.webdavSyncSettings) return true
        val result = WebDavSync.pullOrSync(
            app = this,
            selection = WebDavSync.Selection(
                sourceProfile = if (account.enabled) WebDavSync.SOURCE_ALL else cur.webdavSourceProfile,
                syncDevices = cur.webdavSyncDevices,
                syncServer = !account.enabled && !BuildConfig.LOCK_SERVERS && cur.webdavSyncServer,
                syncSettings = cur.webdavSyncSettings,
            ),
            uploadAfterMerge = upload || (cur.webdavSyncSettings && cur.pendingSettings.isNotEmpty()),
            pushLocalSettings = cur.pendingSettings.isNotEmpty(),
            mergeWithLocal = true,
            scope = scope,
        )
        return result.isSuccess
    }

    /** Debounce local changes while retaining any pending preference edit through retries. */
    fun scheduleWebDavAutoSync(delayMs: Long = if (account.enabled) 600L else 3500L) {
        val scope = account.syncScope
        if (!canCloudSync(settings.value)) return
        synchronized(scheduleLock) {
            if (scope !== account.syncScope) return
            autoSyncJob?.cancel()
            autoSyncJob = appScope.launch {
                delay(delayMs)
                var retryMs = 3_000L
                while (isActive && account.syncScope === scope && canCloudSync(settings.value)) {
                    if (runWebDavAutoSyncNow(scope) || !account.enabled) break
                    delay(retryMs)
                    retryMs = (retryMs * 2).coerceAtMost(60_000L)
                }
            }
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
        val saved = devices.get(code)
        if (saved != null && ':' in code) {
            return startDirectSession(code, viewOnly, saved.hostKey, pairing, monitorMode, initialExtend)
        }
        android.util.Log.i(
            "airhand",
            "connecting to $code${if (monitorMode) " (second monitor)" else if (viewOnly) " (view only)" else ""}",
        )
        backgroundTransfer.onRemoteSessionStarted()
        // 若已有指向同一台设备的活跃会话，直接切换焦点恢复而不重连；
        // 若是另一台新设备，将当前活跃会话转入后台低功耗保活，支持同时控制多台电脑！
        val existing = _sessions.value.firstOrNull {
            it.directAddr == null && it.code == code && it.monitorMode == monitorMode && it.canResume
        }
        if (existing != null) {
            existing.setViewOnly(viewOnly || monitorMode)
            focusSession(existing)
            return existing
        }
        _session.value?.setBackground(true)
        _sessionSuspended.value = false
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
        return launchSession(s)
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
        val existing = _sessions.value.firstOrNull {
            it.directAddr == addr && it.monitorMode == monitorMode && it.canResume
        }
        if (existing != null) {
            existing.setViewOnly(viewOnly || monitorMode)
            focusSession(existing)
            return existing
        }
        _session.value?.setBackground(true)
        _sessionSuspended.value = false
        val normalizedAddr = if (':' !in addr) "$addr:4434" else addr
        val s = RemoteSession(
            this,
            code = addr,
            resume = null,
            initialViewOnly = viewOnly || monitorMode,
            hostKey = devices.get(addr)?.hostKey
                ?: devices.get(normalizedAddr)?.hostKey
                ?: devices.findByHostKey(hostKey)?.hostKey,
            pairing = pairing,
            monitorMode = monitorMode,
            initialExtend = initialExtend,
            directAddr = addr,
        )
        return launchSession(s)
    }

    private fun launchSession(s: RemoteSession): RemoteSession {
        val previous = _sessions.value
        val retained = previous.filter { it.canResume }.takeLast(5)
        _sessions.value = retained + s
        _session.value = s
        previous.filterNot { it in retained }.forEach { it.close() }
        appScope.launch {
            s.phase.first { phase ->
                app.airhand.android.core.TransferNotification.refresh(this@AirhandApp)
                phase is RemoteSession.Phase.Failed || phase is RemoteSession.Phase.Ended || phase == RemoteSession.Phase.Closed
            }
        }
        s.start()
        return s
    }

    fun endSession(s: RemoteSession? = _session.value) {
        s?.close()
        if (s != null) {
            val remaining = _sessions.value.filter { it !== s }
            _sessions.value = remaining
            if (_session.value === s) {
                val next = remaining.lastOrNull()
                _session.value = next
                _sessionSuspended.value = next != null
            }
            app.airhand.android.core.TransferNotification.refresh(this)
            if (remaining.isEmpty()) backgroundTransfer.refresh()
        }
    }

    fun endAllSessions() {
        val all = _sessions.value
        _sessions.value = emptyList()
        _session.value = null
        _sessionSuspended.value = false
        for (s in all) s.close()
        app.airhand.android.core.TransferNotification.refresh(this)
        backgroundTransfer.refresh()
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
                            if (temp.hello.value == null) {
                                kotlinx.coroutines.delay(50L)
                                continue
                            }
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

    /** 改设置。服务器、证书指纹、本机名称变了要重新连接（清掉第一次连接时记下的指纹也算） */
    fun updateSettings(f: (Settings) -> Settings) = updateSettings(skipAutoSync = false, f = f)

    fun updateSettings(skipAutoSync: Boolean, f: (Settings) -> Settings) {
        val old = settings.value
        settings.update { current ->
            val edited = f(current)
            if (skipAutoSync || !canCloudSync(current)) edited else WebDavSync.trackSettingsEdits(current, edited)
        }
        val now = settings.value
        if (old.updateChannel != now.updateChannel) updater.channelChanged()
        if (!old.checkUpdates && now.checkUpdates) updater.autoCheck()
        val trustReset = old.trustedFp.isNotEmpty() && now.trustedFp.isEmpty()
        if (old.server != now.server || old.fingerprint != now.fingerprint || old.deviceName != now.deviceName || trustReset) {
            endAllSessions()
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
        if (old.devicePreview && !now.devicePreview && ::devicePreviews.isInitialized) {
            devicePreviews.clear()
        }
        if (old.webdavAutoSync != now.webdavAutoSync ||
            old.webdavAutoSyncIntervalMin != now.webdavAutoSyncIntervalMin ||
            old.webdavUrl != now.webdavUrl
        ) {
            refreshWebDavPeriodicSync()
        }
        if (account.enabled && ((!old.webdavSyncSettings && now.webdavSyncSettings) ||
                (!old.webdavSyncDevices && now.webdavSyncDevices))) {
            scheduleWebDavAutoSync(delayMs = 0)
        } else if (!skipAutoSync && old != now && canCloudSync(now)) {
            // 仅更新时间/缓存字段变更不重复触发同步；本地修改设置后以本地新值为准推送，绝不用云端旧设置回滚
            val onlySyncMeta = old.copy(
                webdavLastSyncAt = now.webdavLastSyncAt,
                cachedPeerDirectAddrs = now.cachedPeerDirectAddrs,
            ) == now
            if (!onlySyncMeta) scheduleWebDavAutoSync()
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

    fun write(text: String, label: String = "AirHand") {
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
