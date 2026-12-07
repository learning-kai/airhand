package app.airhand.android.core

import android.os.SystemClock
import app.airhand.android.AirhandApp
import app.airhand.android.controller.RemoteSession
import app.airhand.android.data.SavedDevice
import app.airhand.android.data.Settings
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
import kotlinx.coroutines.withTimeoutOrNull

/**
 * 未远控时的轻量后台传文件连接管理器：
 * - 开启设置 `quickTransferBackground` 后，在主远控未建立时自动连向指定或最近使用的已配对电脑；
 * - 携带 `transferOnly = true`（`CAP_TRANSFER_ONLY`）：只建立端到端加密控制/文件流，
 *   电脑端不唤醒屏幕、不抓屏、不建虚拟屏、不断开锁屏；
 * - 应用退到后台且无进行中的文件传输超过 60 秒后自动断开连接以节省电量。
 */
class BackgroundTransferManager(private val app: AirhandApp) {
    data class State(
        val enabled: Boolean = false,
        val target: SavedDevice? = null,
        val phase: RemoteSession.Phase? = null,
    )

    private val lock = Any()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private var foreground = false
    @Volatile
    private var lastActivityMs = 0L
    private var bgSession: RemoteSession? = null
    private var phaseJob: Job? = null
    private var reaperJob: Job? = null

    private val _state = MutableStateFlow(State())
    val state: StateFlow<State> = _state.asStateFlow()

    fun resolveTarget(
        settings: Settings = app.settings.value,
        devices: List<SavedDevice> = app.devices.flow.value,
    ): SavedDevice? {
        val preferred = settings.quickTransferTargetCode.trim()
        if (preferred.isNotEmpty()) {
            devices.firstOrNull { it.code == preferred }?.let { return it }
        }
        return devices.firstOrNull { OsKind.of(it.hostOs) in DESKTOP_OS } ?: devices.firstOrNull()
    }

    fun canAutoTransfer(): Boolean = app.settings.value.quickTransferBackground && resolveTarget() != null

    fun liveSession(): RemoteSession? = synchronized(lock) {
        bgSession?.takeIf { it.canOfferFiles() }
    }

    fun markActivity() {
        lastActivityMs = SystemClock.elapsedRealtime()
    }

    fun setForeground(fg: Boolean) {
        synchronized(lock) {
            foreground = fg
            if (fg) {
                reaperJob?.cancel()
                reaperJob = null
            } else if (bgSession != null) {
                scheduleReaperLocked()
            }
        }
        refresh()
    }

    fun onRemoteSessionStarted() {
        disconnect()
    }

    fun warmUp() {
        if (!canAutoTransfer() || app.session.value != null) return
        markActivity()
        ensureConnected(retryIfWaiting = true)
    }

    fun refresh() {
        val settings = app.settings.value
        val enabled = settings.quickTransferBackground
        val target = resolveTarget(settings, app.devices.flow.value)
        val hasRemote = app.session.value != null
        var notifyChanged = false
        synchronized(lock) {
            if (!enabled || hasRemote || target == null) {
                if (bgSession != null) {
                    closeCurrentLocked()
                    notifyChanged = true
                }
                _state.value = State(enabled = enabled, target = target, phase = null)
                return@synchronized
            }
            if (bgSession?.code != target.code && bgSession != null) {
                closeCurrentLocked()
                notifyChanged = true
            }
            val recent = lastActivityMs > 0L && (SystemClock.elapsedRealtime() - lastActivityMs) < IDLE_CLOSE_MS
            if (bgSession == null && (foreground || recent)) {
                ensureConnectedLocked(target, retryIfWaiting = false)
                notifyChanged = true
            } else {
                _state.value = State(enabled = true, target = target, phase = bgSession?.phase?.value)
                if (!foreground && bgSession != null && reaperJob == null) {
                    scheduleReaperLocked()
                }
            }
        }
        if (notifyChanged) {
            TransferNotification.refresh(app)
        }
    }

    fun ensureConnected(retryIfWaiting: Boolean = true): RemoteSession? {
        val settings = app.settings.value
        val target = resolveTarget(settings, app.devices.flow.value)
        if (!settings.quickTransferBackground || app.session.value != null || target == null) {
            return null
        }
        val session = synchronized(lock) {
            ensureConnectedLocked(target, retryIfWaiting)
        }
        TransferNotification.refresh(app)
        return session
    }

    suspend fun awaitLiveSession(timeoutMs: Long = 10_000L): RemoteSession? = withContext(Dispatchers.IO) {
        app.session.value?.takeIf { it.canOfferFiles() }?.let { return@withContext it }
        if (!canAutoTransfer()) return@withContext null
        markActivity()
        val s = ensureConnected(retryIfWaiting = true) ?: return@withContext null
        if (s.canOfferFiles()) return@withContext s
        val terminal = withTimeoutOrNull(timeoutMs) {
            s.phase.first {
                it is RemoteSession.Phase.Live ||
                    it is RemoteSession.Phase.Failed ||
                    it is RemoteSession.Phase.Ended ||
                    it is RemoteSession.Phase.Closed
            }
        }
        if (terminal is RemoteSession.Phase.Live && s.canOfferFiles()) {
            markActivity()
            s
        } else {
            null
        }
    }

    fun disconnect() {
        val settings = app.settings.value
        val target = resolveTarget(settings, app.devices.flow.value)
        val closedAny = synchronized(lock) {
            val had = bgSession != null
            closeCurrentLocked()
            _state.value = State(enabled = settings.quickTransferBackground, target = target, phase = null)
            had
        }
        if (closedAny) {
            TransferNotification.refresh(app)
        }
    }

    private fun ensureConnectedLocked(target: SavedDevice, retryIfWaiting: Boolean): RemoteSession {
        val cur = bgSession
        if (cur != null && cur.code == target.code) {
            val ph = cur.phase.value
            val dead = ph is RemoteSession.Phase.Failed ||
                ph is RemoteSession.Phase.Ended ||
                ph is RemoteSession.Phase.Closed
            if (!dead) {
                if (retryIfWaiting && ph is RemoteSession.Phase.WaitingHost) {
                    cur.retryNow()
                }
                if (!foreground && reaperJob == null) {
                    scheduleReaperLocked()
                }
                return cur
            }
            closeCurrentLocked()
        } else if (cur != null) {
            closeCurrentLocked()
        }

        val s = RemoteSession(
            app = app,
            code = target.code,
            resume = target.resume,
            initialViewOnly = true,
            hostKey = target.hostKey,
            pairing = null,
            monitorMode = false,
            initialExtend = null,
            directAddr = null,
            transferOnly = true,
        )
        bgSession = s
        _state.value = State(enabled = true, target = target, phase = s.phase.value)
        phaseJob = scope.launch {
            s.phase.collect { ph ->
                var updated = false
                synchronized(lock) {
                    if (bgSession === s) {
                        val settings = app.settings.value
                        val resolved = resolveTarget(settings, app.devices.flow.value) ?: target
                        _state.value = State(
                            enabled = settings.quickTransferBackground,
                            target = resolved,
                            phase = ph,
                        )
                        updated = true
                    }
                }
                if (updated) {
                    TransferNotification.refresh(app)
                }
            }
        }
        if (!foreground) {
            scheduleReaperLocked()
        }
        s.start()
        return s
    }

    private fun closeCurrentLocked() {
        reaperJob?.cancel()
        reaperJob = null
        phaseJob?.cancel()
        phaseJob = null
        bgSession?.close()
        bgSession = null
    }

    private fun scheduleReaperLocked() {
        reaperJob?.cancel()
        reaperJob = scope.launch {
            while (isActive) {
                delay(REAPER_POLL_MS)
                val s = synchronized(lock) {
                    if (foreground) {
                        reaperJob = null
                        return@launch
                    }
                    bgSession
                } ?: break
                val busy = runCatching { s.isFilesBusy() }.getOrDefault(false)
                if (busy) {
                    lastActivityMs = SystemClock.elapsedRealtime()
                    continue
                }
                val idle = SystemClock.elapsedRealtime() - lastActivityMs
                if (idle >= IDLE_CLOSE_MS) {
                    val didClose = synchronized(lock) {
                        if (!foreground && bgSession === s) {
                            closeCurrentLocked()
                            val settings = app.settings.value
                            _state.value = State(
                                enabled = settings.quickTransferBackground,
                                target = resolveTarget(settings, app.devices.flow.value),
                                phase = null,
                            )
                            true
                        } else {
                            false
                        }
                    }
                    if (didClose) {
                        TransferNotification.refresh(app)
                    }
                    break
                }
            }
        }
    }

    companion object {
        private const val IDLE_CLOSE_MS = 60_000L
        private const val REAPER_POLL_MS = 15_000L
        private val DESKTOP_OS = setOf(OsKind.WINDOWS, OsKind.MAC, OsKind.LINUX)
    }
}
