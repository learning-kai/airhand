package app.airhand.android.core

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.SystemClock
import android.util.Base64
import app.airhand.android.AirhandApp
import app.airhand.android.controller.RemoteSession
import app.airhand.android.data.SavedDevice
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger

/**
 * 混合在线状态 + 加密预览管理器（v0.9.28）：
 * 1. 始终通过中继协议 `#372 DevicePresence` 订阅已配对设备的实时在线/离线状态（极低开销，关闭缩略图开关时同样即时显示绿点）；
 * 2. 当开启「预载在线设备预览」时，对在线（或同账号免配对）设备发起 `transferOnly = true` 静默轻量连接抓取端到端加密 JPEG 缩略图
 *    （不唤醒休眠屏幕、不触发锁屏/防窥）；中继确认离线的设备直接跳过握手探测；
 * 3. 结合局域网 / Tailscale 扫描结果与活跃会话实时回写，最多 2 路并发、45 秒缓存、按账号隔离。
 */
class DevicePreviewManager(private val app: AirhandApp) {
    enum class Status { IDLE, PROBING, ONLINE, LOCKED, OFFLINE }

    data class Entry(
        val status: Status = Status.IDLE,
        val bitmap: Bitmap? = null,
        val updatedAtMs: Long = 0L,
    )

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val semaphore = Semaphore(MAX_CONCURRENCY)
    private val reqSeq = AtomicInteger(100)
    private val watchGen = AtomicInteger(0)
    private val activeJobs = ConcurrentHashMap<String, Job>()
    private val _entries = MutableStateFlow<Map<String, Entry>>(emptyMap())
    val entries: StateFlow<Map<String, Entry>> = _entries.asStateFlow()

    private val _busy = MutableStateFlow(false)
    val busy: StateFlow<Boolean> = _busy.asStateFlow()

    @Volatile private var generation = 0
    @Volatile private var active = false
    @Volatile private var watchedDevices: List<SavedDevice> = emptyList()
    @Volatile private var lastWatchSignature: String = ""
    @Volatile private var serverPresence: Map<Int, Boolean> = emptyMap()
    private val activeConsumers = AtomicInteger(0)

    init {
        scope.launch {
            app.controller.devicePresence.collect { presence ->
                serverPresence = presence
                if (!active) return@collect
                reconcileServerPresence(presence)
            }
        }
    }

    fun keyOf(d: SavedDevice): String {
        val hk = d.hostKey?.trim()?.lowercase().orEmpty()
        return if (hk.isNotEmpty()) "k:$hk" else "c:${d.code.trim()}"
    }

    private fun parseCodeInt(code: String): Int? {
        val digits = code.filter { it.isDigit() }
        if (digits.length != 6 || ':' in code) return null
        return digits.toIntOrNull()
    }

    private fun canSilentProbe(device: SavedDevice): Boolean {
        if (!device.hostKey.isNullOrBlank()) return true
        if (findLiveSession(device) != null) return true
        return app.account.enabled && app.account.isAuthenticatedLocal()
    }

    fun acquire() {
        activeConsumers.incrementAndGet()
        active = true
    }

    fun release() {
        if (activeConsumers.decrementAndGet() <= 0) {
            activeConsumers.set(0)
            active = false
            cancelPending()
            lastWatchSignature = ""
            watchedDevices = emptyList()
            val g = watchGen.incrementAndGet()
            scope.launch { app.controller.watchDevices(g, emptyList()) }
        }
    }

    fun setActive(enabled: Boolean) {
        active = enabled
        if (!enabled) {
            activeConsumers.set(0)
            cancelPending()
            lastWatchSignature = ""
            watchedDevices = emptyList()
            val g = watchGen.incrementAndGet()
            scope.launch { app.controller.watchDevices(g, emptyList()) }
        }
    }

    fun clear() {
        generation++
        cancelPending()
        lastWatchSignature = ""
        serverPresence = emptyMap()
        _entries.value = emptyMap()
        _busy.value = false
        val g = watchGen.incrementAndGet()
        scope.launch { app.controller.watchDevices(g, emptyList()) }
    }

    /** 仅清掉已缓存的缩略图位图（用户关闭「预载在线设备预览」时调用，同时保留轻量在线状态） */
    fun clearBitmapsOnly() {
        cancelPending()
        _entries.update { cur ->
            cur.mapValues { (_, v) ->
                if (v.status == Status.PROBING) v.copy(status = Status.IDLE, bitmap = null)
                else v.copy(bitmap = null)
            }
        }
    }

    /** 局域网 / Tailscale 扫描发现主机后，立即将对应已保存设备标记为在线 */
    fun noteLanDiscovered(hosts: List<DiscoveredHost>) {
        if (hosts.isEmpty()) return
        val keys = hosts.mapNotNull { it.hostKey.trim().lowercase().takeIf { k -> k.isNotEmpty() } }.toSet()
        val addrs = hosts.flatMap { h -> h.addrs.map { a -> if (':' in a) a else "$a:${h.directPort}" } }.toSet()
        val now = SystemClock.elapsedRealtime()
        val gen = generation
        for (d in watchedDevices) {
            val hk = d.hostKey?.trim()?.lowercase()
            val matched = (!hk.isNullOrEmpty() && hk in keys) || (d.code in addrs)
            if (matched) {
                val key = keyOf(d)
                putEntry(key, gen) { cur ->
                    val nextStatus = if (cur.status == Status.LOCKED) Status.LOCKED else Status.ONLINE
                    cur.copy(status = nextStatus, updatedAtMs = now)
                }
            }
        }
    }

    private fun cancelPending() {
        val jobs = activeJobs.values.toList()
        activeJobs.clear()
        jobs.forEach { it.cancel() }
        _busy.value = false
    }

    private fun syncPresenceWatch(devices: List<SavedDevice>) {
        watchedDevices = devices
        val serverConnected = app.controller.server.value is ServerState.Connected
        val pairs = ArrayList<Pair<Int, String>>(devices.size.coerceAtMost(MAX_WATCHED))
        for (d in devices) {
            if (pairs.size >= MAX_WATCHED) break
            val num = parseCodeInt(d.code) ?: continue
            val resume = d.resume?.takeIf { it.length == 32 && !it.all { c -> c == '0' } } ?: continue
            pairs.add(num to resume)
        }
        val sig = "${if (serverConnected) "1" else "0"}|${pairs.joinToString(",") { "${it.first}:${it.second.take(6)}" }}"
        if (sig != lastWatchSignature) {
            lastWatchSignature = sig
            if (serverConnected) {
                val g = watchGen.incrementAndGet()
                scope.launch { app.controller.watchDevices(g, pairs) }
            }
        }
        if (serverPresence.isNotEmpty()) {
            reconcileServerPresence(serverPresence)
        }
    }

    private fun reconcileServerPresence(presence: Map<Int, Boolean>) {
        val list = watchedDevices
        if (list.isEmpty()) return
        val now = SystemClock.elapsedRealtime()
        val gen = generation
        val wantThumbs = active && app.settings.value.devicePreview
        for (d in list) {
            val num = parseCodeInt(d.code) ?: continue
            val online = presence[num] ?: continue
            val key = keyOf(d)
            if (!online) {
                activeJobs.remove(key)?.cancel()
                putEntry(key, gen) { cur -> cur.copy(status = Status.OFFLINE, updatedAtMs = now) }
            } else {
                val prev = _entries.value[key]
                val wasOfflineOrIdle = prev == null || prev.status == Status.IDLE || prev.status == Status.OFFLINE
                putEntry(key, gen) { cur ->
                    val nextStatus = if (cur.status == Status.LOCKED) Status.LOCKED else Status.ONLINE
                    cur.copy(status = nextStatus, updatedAtMs = if (cur.bitmap != null) cur.updatedAtMs else now)
                }
                if (wantThumbs && (wasOfflineOrIdle || prev?.bitmap == null)) {
                    scheduleOne(d, force = false)
                }
            }
        }
        updateBusy()
    }

    fun scheduleAll(devices: List<SavedDevice>, force: Boolean = false) {
        if (!active) return
        syncPresenceWatch(devices)
        if (!app.settings.value.devicePreview) return
        devices.forEach { scheduleOne(it, force) }
    }

    fun scheduleOne(device: SavedDevice, force: Boolean = false) {
        if (!active || !app.settings.value.devicePreview) return
        val live = findLiveSession(device)
        if (!canSilentProbe(device)) return
        val codeNum = parseCodeInt(device.code)
        val serverOnline = codeNum?.let { serverPresence[it] }
        val key = keyOf(device)
        if (!force && live == null && serverOnline == false) {
            putEntry(key, generation) { it.copy(status = Status.OFFLINE, updatedAtMs = SystemClock.elapsedRealtime()) }
            return
        }
        val now = SystemClock.elapsedRealtime()
        val existing = _entries.value[key]
        if (!force && existing != null && existing.bitmap != null && existing.updatedAtMs > 0L && now - existing.updatedAtMs < TTL_MS) {
            return
        }
        if (!force && existing != null && existing.status == Status.OFFLINE && existing.updatedAtMs > 0L && now - existing.updatedAtMs < TTL_MS) {
            return
        }
        if (activeJobs[key]?.isActive == true) {
            if (!force) return
            activeJobs.remove(key)?.cancel()
        }
        val gen = generation
        val job = scope.launch {
            updateBusy()
            try {
                semaphore.withPermit {
                    if (gen != generation || !active || !app.settings.value.devicePreview) return@withPermit
                    probeDevice(device, key, gen)
                }
            } finally {
                activeJobs.remove(key)
                updateBusy()
            }
        }
        activeJobs[key] = job
        updateBusy()
    }

    private fun updateBusy() {
        _busy.value = activeJobs.values.any { it.isActive }
    }

    private fun findLiveSession(d: SavedDevice): RemoteSession? {
        val hk = d.hostKey?.trim()
        return app.sessions.value.firstOrNull { s ->
            s.phase.value == RemoteSession.Phase.Live &&
                (s.code == d.code || s.directAddr == d.code || (!hk.isNullOrEmpty() && s.hostKey.equals(hk, ignoreCase = true)))
        }
    }

    private fun putEntry(key: String, gen: Int, transform: (Entry) -> Entry) {
        if (gen != generation) return
        _entries.update { cur ->
            val prev = cur[key] ?: Entry()
            cur + (key to transform(prev))
        }
    }

    private suspend fun fetchSnapshot(session: RemoteSession): JSONObject? {
        val id = reqSeq.getAndIncrement()
        val deferred = CompletableDeferred<JSONObject?>()
        val collector = scope.launch(start = CoroutineStart.UNDISPATCHED) {
            session.fsEvents.collect { (respId, resp) ->
                if (respId == id) deferred.complete(resp)
            }
        }
        return try {
            val req = JSONObject()
                .put("op", "snapshot")
                .put("maxWidth", 480)
                .put("quality", 68)
            if (!session.sendFs(id, req)) {
                null
            } else {
                withTimeoutOrNull(SNAPSHOT_TIMEOUT_MS) { deferred.await() }
            }
        } finally {
            collector.cancel()
        }
    }

    private fun applySnapshot(key: String, gen: Int, resp: JSONObject?, fallbackLocked: Boolean = false) {
        val now = SystemClock.elapsedRealtime()
        if (resp == null || resp.optString("kind") != "snapshot") {
            val st = if (fallbackLocked) Status.LOCKED else Status.ONLINE
            putEntry(key, gen) { it.copy(status = st, updatedAtMs = now) }
            return
        }
        val locked = resp.optBoolean("locked", false) || fallbackLocked
        val nextStatus = if (locked) Status.LOCKED else Status.ONLINE
        val b64 = resp.optString("data", "")
        val bmp = if (b64.isNotEmpty()) {
            runCatching {
                val bytes = Base64.decode(b64, Base64.DEFAULT)
                BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
            }.getOrNull()
        } else {
            null
        }
        if (bmp != null) {
            putEntry(key, gen) { Entry(status = nextStatus, bitmap = bmp, updatedAtMs = now) }
        } else {
            putEntry(key, gen) { it.copy(status = nextStatus, updatedAtMs = now) }
        }
    }

    private suspend fun probeDevice(device: SavedDevice, key: String, gen: Int) {
        val live = findLiveSession(device)
        if (live != null) {
            val isLocked = live.hostLocked.value == true
            if (live.hello.value?.supportsPreview == true) {
                applySnapshot(key, gen, fetchSnapshot(live), fallbackLocked = isLocked)
            } else {
                val st = if (isLocked) Status.LOCKED else Status.ONLINE
                putEntry(key, gen) { it.copy(status = st, updatedAtMs = SystemClock.elapsedRealtime()) }
            }
            return
        }

        val codeNum = parseCodeInt(device.code)
        val serverOnline = codeNum?.let { serverPresence[it] }
        if (serverOnline == false) {
            putEntry(key, gen) { it.copy(status = Status.OFFLINE, updatedAtMs = SystemClock.elapsedRealtime()) }
            return
        }

        if (_entries.value[key]?.status.let { it == null || it == Status.IDLE }) {
            putEntry(key, gen) { it.copy(status = Status.PROBING) }
        }

        val direct = device.code.takeIf { ':' in it }
        val temp = RemoteSession(
            app,
            code = device.code,
            resume = device.resume,
            initialViewOnly = false,
            hostKey = device.hostKey,
            directAddr = direct,
            transferOnly = true,
        )
        try {
            temp.start()
            val deadline = SystemClock.elapsedRealtime() + CONNECT_TIMEOUT_MS
            var connected = false
            var terminalProblem: String? = null
            var waitingHost = false
            while (SystemClock.elapsedRealtime() < deadline) {
                if (gen != generation || !active || !app.settings.value.devicePreview) return
                when (val ph = temp.phase.value) {
                    RemoteSession.Phase.Live -> {
                        connected = true
                        break
                    }
                    is RemoteSession.Phase.Failed -> {
                        terminalProblem = ph.reason.kind
                        break
                    }
                    is RemoteSession.Phase.Ended -> {
                        terminalProblem = ph.reason.kind
                        break
                    }
                    is RemoteSession.Phase.WaitingHost -> {
                        waitingHost = true
                        break
                    }
                    RemoteSession.Phase.Closed -> break
                    else -> delay(60L)
                }
            }
            if (!connected) {
                val now = SystemClock.elapsedRealtime()
                val nextStatus = when {
                    terminalProblem in PAIRING_PROBLEMS -> Status.ONLINE
                    waitingHost || terminalProblem in OFFLINE_PROBLEMS -> Status.OFFLINE
                    serverPresence[codeNum] == true -> Status.ONLINE
                    else -> Status.OFFLINE
                }
                putEntry(key, gen) { it.copy(status = nextStatus, updatedAtMs = now) }
                return
            }
            // 等待 Hello 到达以读取 supportsPreview（通常随 Live 立即就绪）
            val helloDeadline = SystemClock.elapsedRealtime() + 1_500L
            while (temp.hello.value == null && SystemClock.elapsedRealtime() < helloDeadline) {
                if (gen != generation) return
                delay(40L)
            }
            if (temp.hello.value?.supportsPreview == true) {
                applySnapshot(key, gen, fetchSnapshot(temp))
            } else {
                putEntry(key, gen) { it.copy(status = Status.ONLINE, updatedAtMs = SystemClock.elapsedRealtime()) }
            }
        } catch (_: Exception) {
            val fallback = if (serverPresence[codeNum] == true) Status.ONLINE else Status.OFFLINE
            putEntry(key, gen) { it.copy(status = fallback, updatedAtMs = SystemClock.elapsedRealtime()) }
        } finally {
            temp.close()
        }
    }

    companion object {
        private const val MAX_CONCURRENCY = 2
        private const val MAX_WATCHED = 128
        private const val TTL_MS = 45_000L
        private const val CONNECT_TIMEOUT_MS = 7_000L
        private const val SNAPSHOT_TIMEOUT_MS = 4_500L
        private val PAIRING_PROBLEMS = setOf("pairingRequired", "pairingFailed", "pairingUnavailable", "hostKeyChanged")
        private val OFFLINE_PROBLEMS = setOf("hostOffline", "codeNotFound")
    }
}
