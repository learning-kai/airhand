package app.airhand.android.controller

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import app.airhand.android.BuildConfig
import app.airhand.android.core.DiscoveredHost
import app.airhand.android.core.Native
import app.airhand.android.core.PathKind
import app.airhand.android.core.Problem
import app.airhand.android.core.ServerState
import app.airhand.android.data.Settings
import app.airhand.android.data.EndpointFailover
import app.airhand.android.data.SettingsStore
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONArray
import org.json.JSONObject
import kotlin.concurrent.thread

/**
 * 控制端与中转服务器的连接（Rust 的 `ControllerService`）：应用在前台、或者有会话时保持连接，
 * 掉线后 Rust 那边自动重连。应用退到后台、也没有会话一段时间后断开，省电。
 * 监听系统默认网络切换：处于未连接/退避等待状态时立即重连，已连接状态不打断（由 QUIC 连接迁移接管）。
 */
class ControllerClient(
    context: Context,
    private val settings: SettingsStore,
    private val currentAccountToken: () -> String?,
) {
    private val appCtx = context.applicationContext
    private val lock = Any()

    @Volatile
    private var handle = 0L
    private var foreground = false
    private var users = 0
    private var wifiLock: WifiManager.WifiLock? = null
    private val main = Handler(Looper.getMainLooper())
    private val stopLater = Runnable {
        synchronized(lock) {
            if (!foreground && users == 0) stopLocked()
        }
    }

    private val _server = MutableStateFlow<ServerState>(ServerState.Connecting)
    val server: StateFlow<ServerState> = _server.asStateFlow()

    private val _hostOnline = MutableSharedFlow<String>(extraBufferCapacity = 16)

    /** 在等的被控端（6 位控制码）重新上线了 */
    val hostOnline: SharedFlow<String> = _hostOnline.asSharedFlow()

    private val _devicePresence = MutableStateFlow<Map<Int, Boolean>>(emptyMap())

    /** 中继服务器推送的已订阅设备实时在线状态（#372 DevicePresence，key 为 6 位数字控制码） */
    val devicePresence: StateFlow<Map<Int, Boolean>> = _devicePresence.asStateFlow()

    init {
        runCatching {
            val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            cm?.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    onNetworkChanged()
                }
            })
        }
    }

    /** 切换 Wi-Fi / 流量时如果当前未连上服务器，跳过指数退避立刻重连；已连上时交由 QUIC 无缝迁移 */
    private fun onNetworkChanged() = synchronized(lock) {
        if (handle != 0L && foreground && users == 0 && _server.value is ServerState.Disconnected) {
            stopLocked()
            startLocked()
        }
    }

    /** 底层物理网卡或 VPN 绑定句柄变更：空闲或断连状态立刻重建 endpoint，防止平板 Wi-Fi 绑定过期 netId 或错走代理 */
    fun onPhysicalNetworkChanged() = synchronized(lock) {
        if (handle != 0L && users == 0 && foreground) {
            stopLocked()
            startLocked()
        }
    }

    private fun acquireWifiLockLocked() {
        if (wifiLock?.isHeld == true) return
        runCatching {
            val wm = appCtx.getSystemService(Context.WIFI_SERVICE) as? WifiManager ?: return
            val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                WifiManager.WIFI_MODE_FULL_LOW_LATENCY
            } else {
                @Suppress("DEPRECATION")
                WifiManager.WIFI_MODE_FULL_HIGH_PERF
            }
            wifiLock = wm.createWifiLock(mode, "airhand:ctl-p2p").apply {
                setReferenceCounted(false)
                acquire()
            }
        }
    }

    private fun releaseWifiLockLocked() {
        runCatching { wifiLock?.takeIf { it.isHeld }?.release() }
        wifiLock = null
    }

    /** 应用进入 / 离开前台 */
    fun setForeground(fg: Boolean) = synchronized(lock) {
        foreground = fg
        if (fg) {
            main.removeCallbacks(stopLater)
            startLocked()
        } else if (users == 0) {
            main.removeCallbacks(stopLater)
            main.postDelayed(stopLater, IDLE_STOP_MS)
        }
    }

    /** 会话开始用这条连接（会话结束时 [release]） */
    fun acquire() = synchronized(lock) {
        users++
        main.removeCallbacks(stopLater)
        acquireWifiLockLocked()
        startLocked()
    }

    fun release() = synchronized(lock) {
        users = (users - 1).coerceAtLeast(0)
        if (users == 0) {
            releaseWifiLockLocked()
            if (!foreground) {
                main.removeCallbacks(stopLater)
                main.postDelayed(stopLater, IDLE_STOP_MS)
            }
        }
    }

    /** 服务器设置变了：用新设置重新连接（正在进行的会话会断开） */
    fun restart() = synchronized(lock) {
        stopLocked()
        if (foreground || users > 0) startLocked()
    }

    /** Clear the controller's in-memory relay credential as soon as account access ends. */
    fun clearRelayToken() = synchronized(lock) {
        if (handle != 0L) Native.ctlSetRelayToken(handle, null)
        foreground = false
        main.removeCallbacks(stopLater)
        releaseWifiLockLocked()
        stopLocked()
    }

    private fun startLocked() {
        if (handle != 0L) return
        val s = settings.value
        val cfg = JSONObject()
            .put("server", s.server)
            .put("fingerprint", s.fingerprint)
            .put("trust", s.trustJson())
            .put("name", settings.deviceName())
            .put("os", osName())
            // 本机的端到端加密身份：配对过的电脑靠它认出本机
            .put("identity", settings.identity())
        if (BuildConfig.LOCK_SERVERS || s.server == BuildConfig.DEFAULT_SERVER) {
            val fallbacks = EndpointFailover.fallbackServersJson(s.server)
            if (fallbacks.length() > 0) cfg.put("fallbackServers", fallbacks)
        }
        firstPartyRelayToken(
            server = s.server,
            fingerprint = s.fingerprint,
            defaultServer = BuildConfig.DEFAULT_SERVER,
            defaultFingerprint = BuildConfig.DEFAULT_SERVER_FP,
            authenticationEnabled = BuildConfig.AUTH_URL.isNotBlank(),
            currentAccountToken = currentAccountToken,
        )?.let { cfg.put("relayToken", it) }
        val h = try {
            Native.ctlStart(cfg.toString())
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "can't start the controller: ${e.message}")
            _server.value = ServerState.Disconnected(Problem("failed", e.message))
            return
        }
        handle = h
        _server.value = if (s.server.isBlank()) ServerState.Unconfigured else ServerState.Connecting
        thread(name = "airhand-ctl-events", isDaemon = true) { pump(h) }
    }

    private fun stopLocked() {
        val h = handle
        if (h == 0L) return
        handle = 0L
        Native.ctlStop(h)
        _devicePresence.value = emptyMap()
        _server.value = if (settings.value.server.isBlank()) ServerState.Unconfigured else ServerState.Connecting
    }

    private fun pump(h: Long) {
        while (handle == h) {
            val text = Native.ctlPollEvent(h, 500) ?: continue
            if (handle != h) break
            val e = runCatching { JSONObject(text) }.getOrNull() ?: continue
            when (e.optString("type")) {
                "server" -> if (handle == h) {
                    val st = ServerState.parse(e.getJSONObject("state"))
                    _server.value = st
                    if (st !is ServerState.Connected) _devicePresence.value = emptyMap()
                }
                "hostOnline" -> _hostOnline.tryEmit(e.optInt("code").toString())
                "devicePresence" -> if (handle == h) {
                    val next = LinkedHashMap<Int, Boolean>()
                    e.optJSONArray("online")?.let { arr ->
                        for (i in 0 until arr.length()) next[arr.optInt(i)] = true
                    }
                    e.optJSONArray("offline")?.let { arr ->
                        for (i in 0 until arr.length()) next[arr.optInt(i)] = false
                    }
                    _devicePresence.value = next
                }
                // 第一次连上服务器：记下它的证书指纹（不重新连接）
                "serverTrust" -> settings.learnTrust(e.optString("server"), e.optString("fp"))
                "identity" -> settings.learnIdentity(e.optString("key"))
            }
        }
    }

    /** 替换在线状态订阅列表（非阻塞，实时快照通过 [devicePresence] 回传；建议在 IO 线程调用） */
    fun watchDevices(generation: Int, devices: List<Pair<Int, String>>) {
        val h = handle
        if (h == 0L) return
        runCatching {
            Native.ctlCall(h, Commands.watchDevices(generation, devices).toString())
        }.onFailure {
            Log.w(TAG, "watchDevices failed: ${it.message}")
        }
    }

    /** 主动扫描同一局域网及 Tailscale 在线被控端（应在后台 IO 线程调用） */
    fun discoverLan(timeoutMs: Int = 800, hints: List<String> = emptyList()): List<DiscoveredHost> {
        val h = synchronized(lock) {
            if (handle == 0L) startLocked()
            handle
        }
        if (h == 0L) return emptyList()
        val wm = appCtx.getSystemService(Context.WIFI_SERVICE) as? WifiManager
        val mlock = runCatching { wm?.createMulticastLock("airhand-lan-discovery")?.apply { setReferenceCounted(false); acquire() } }.getOrNull()
        try {
            val raw = Native.ctlCall(h, Commands.discoverLan(timeoutMs, hints).toString())
            val ok = JSONObject(raw).optJSONArray("ok") ?: return emptyList()
            val out = ArrayList<DiscoveredHost>(ok.length())
            for (i in 0 until ok.length()) {
                val item = ok.optJSONObject(i) ?: continue
                val addrsJson = item.optJSONArray("addrs") ?: JSONArray()
                val addrs = ArrayList<String>(addrsJson.length())
                for (j in 0 until addrsJson.length()) {
                    val a = addrsJson.optString(j)
                    if (a.isNotBlank()) addrs.add(a)
                }
                if (addrs.isEmpty()) continue
                out.add(
                    DiscoveredHost(
                        hostName = item.optString("hostName").ifBlank { addrs[0] },
                        os = item.optString("os"),
                        hostKey = item.optString("hostKey"),
                        directPort = item.optInt("directPort", 4434),
                        addrs = addrs,
                        pathKind = PathKind.fromWire(item.optString("pathKind")) ?: PathKind.LAN,
                    ),
                )
            }
            return out
        } catch (e: Exception) {
            Log.w(TAG, "discoverLan failed: ${e.message}")
            return emptyList()
        } finally {
            runCatching { if (mlock?.isHeld == true) mlock.release() }
        }
    }

    /** 当前的句柄，没有连接（例如设置不对）时为 0。会话的命令见 [Commands] */
    fun handle(): Long = handle

    companion object {
        private const val TAG = "airhand"
        private const val IDLE_STOP_MS = 60_000L

        fun osName(): String = "Android ${Build.VERSION.RELEASE}"
    }
}


internal fun firstPartyRelayToken(
    server: String,
    fingerprint: String,
    defaultServer: String,
    defaultFingerprint: String,
    authenticationEnabled: Boolean,
    currentAccountToken: () -> String?,
): String? {
    if (!authenticationEnabled) return null
    val expectedServer = defaultServer.trim()
    if (expectedServer.isEmpty() || server.trim() != expectedServer) return null

    fun normalizedFingerprint(value: String): String =
        value.filterNot { it == ':' || it.isWhitespace() }.lowercase()

    val expectedFingerprint = normalizedFingerprint(defaultFingerprint)
    if (expectedFingerprint.length != 64 || expectedFingerprint.any { it !in "0123456789abcdef" }) {
        return null
    }
    if (normalizedFingerprint(fingerprint) != expectedFingerprint) return null
    return currentAccountToken()?.takeIf { it.isNotBlank() }
}
