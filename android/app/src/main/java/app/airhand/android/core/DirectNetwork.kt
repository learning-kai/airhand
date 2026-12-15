package app.airhand.android.core

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.util.Log
import okhttp3.Dns
import java.io.IOException
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.Proxy
import java.net.Socket
import java.net.URL
import java.util.concurrent.ConcurrentHashMap
import javax.net.SocketFactory

/**
 * 底层物理网络直连选路器（Android）：
 *
 * 针对 Clash / Mihomo / FlClash / sing-box / v2rayNG 等 VPN 代理开启后的「规则」或「全局 + Fake-IP」模式：
 * 1. 通过 [ConnectivityManager] 持续跟踪具备 `NET_CAPABILITY_INTERNET` 且 `NET_CAPABILITY_NOT_VPN`
 *    的底层真实物理网络（优先级：以太网 > Wi-Fi > 蜂窝数据）；
 * 2. 将选中的物理 `Network.networkHandle` 实时同步给 Rust 核心（`android_setsocknetwork`），使 QUIC 中转、
 *    STUN 探测、Disco 与 Birthday Paradox 打洞 UDP/TCP 全部直接走物理网卡，完全绕过 VPN TUN 劫持；
 * 3. 提供绑定物理网络的 [SocketFactory]、[Dns] 与 [openConnection]（强制 `Proxy.NO_PROXY`），
 *    供 ScanDrop 与 WebDAV 彻底绕过系统代理与 Clash Fake-IP（`198.18.0.0/15`）污染。
 */
object DirectNetwork {
    private const val TAG = "airhand"
    /** 仅当候选物理网络评分严格高出当前活跃网络 >= 20 分时才主动切换，避免双 Wi-Fi 或 VALIDATED 抖动触发误 rebind */
    private const val SWITCH_HYSTERESIS = 20

    @Volatile
    private var cm: ConnectivityManager? = null

    private val candidates = ConcurrentHashMap<Network, NetworkCapabilities>()

    @Volatile
    private var bestNetwork: Network? = null

    fun install(context: Context, onPhysicalChanged: (() -> Unit)? = null) {
        val manager = context.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            ?: return
        cm = manager
        refreshSnapshot(manager, notify = false, onPhysicalChanged = null)

        val req = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .build()

        runCatching {
            manager.registerNetworkCallback(
                req,
                object : ConnectivityManager.NetworkCallback() {
                    override fun onAvailable(network: Network) {
                        manager.getNetworkCapabilities(network)?.let { candidates[network] = it }
                        recompute(manager, onPhysicalChanged)
                    }

                    override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                        candidates[network] = caps
                        recompute(manager, onPhysicalChanged)
                    }

                    override fun onLost(network: Network) {
                        candidates.remove(network)
                        recompute(manager, onPhysicalChanged)
                    }
                },
            )
        }.onFailure {
            Log.w(TAG, "registerNetworkCallback(NOT_VPN) failed: $it")
        }
    }

    private fun refreshSnapshot(
        manager: ConnectivityManager,
        notify: Boolean,
        onPhysicalChanged: (() -> Unit)?,
    ) {
        runCatching {
            @Suppress("DEPRECATION")
            for (net in manager.allNetworks) {
                val caps = manager.getNetworkCapabilities(net) ?: continue
                if (isUsablePhysical(caps)) {
                    candidates[net] = caps
                }
            }
        }
        recompute(manager, if (notify) onPhysicalChanged else null)
    }

    private fun isUsablePhysical(caps: NetworkCapabilities): Boolean {
        if (!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) return false
        if (!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)) return false
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) return false
        return caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) ||
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)
    }

    private fun score(caps: NetworkCapabilities): Int {
        var s = when {
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> 60
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> 50
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> 20
            else -> 0
        }
        // VALIDATED 仅作为同传输类型加分项，避免国内网络下 Wi-Fi 未通过谷歌连通性校验时
        // 误选蜂窝数据导致 192.168.x.x 局域网直连和发现全部超时；若遇认证门户 Wi-Fi 则降权。
        if (caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)) s += 15
        if (caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL)) s -= 40
        return s
    }

    private fun recompute(manager: ConnectivityManager, onPhysicalChanged: (() -> Unit)?) {
        val prevNet = bestNetwork
        var prevScore: Int? = null
        if (prevNet != null && candidates.containsKey(prevNet)) {
            val prevCaps = runCatching { manager.getNetworkCapabilities(prevNet) }.getOrNull() ?: candidates[prevNet]
            if (prevCaps != null && isUsablePhysical(prevCaps)) {
                prevScore = score(prevCaps)
            }
        }
        var chosen: Network? = null
        var bestScore = Int.MIN_VALUE
        var bestHandle = Long.MAX_VALUE
        for ((net, caps) in candidates.entries) {
            val fresh = runCatching { manager.getNetworkCapabilities(net) }.getOrNull() ?: caps
            if (!isUsablePhysical(fresh)) continue
            val sc = score(fresh)
            val h = net.networkHandle
            if (sc > bestScore || (sc == bestScore && h < bestHandle)) {
                bestScore = sc
                bestHandle = h
                chosen = net
            }
        }
        // 滞回防抖：当前正在使用的物理网络若仍可用，仅在出现明显更优传输类型（分差 >= 20，如蜂窝→Wi-Fi 或认证门户降权）时才切换，
        // 防止双 Wi-Fi 或国内网络 VALIDATED 抖动导致句柄反复横跳、触发 QUIC 误 rebind 断连。
        if (prevNet != null && prevScore != null && chosen != null && chosen != prevNet) {
            if (bestScore < prevScore + SWITCH_HYSTERESIS) {
                chosen = prevNet
            }
        }
        val prevHandle = prevNet?.networkHandle ?: 0L
        val nextHandle = chosen?.networkHandle ?: 0L
        bestNetwork = chosen
        runCatching { Native.setPhysicalNetwork(nextHandle) }
        if (prevHandle != nextHandle) {
            Log.i(TAG, "Android physical direct network handle: $prevHandle -> $nextHandle")
            if (prevHandle != 0L && nextHandle != 0L) {
                onPhysicalChanged?.invoke()
            }
        }
    }

    /** 当前最优非 VPN 物理网络（若未知则实时回查一次） */
    fun current(): Network? {
        bestNetwork?.let { return it }
        val manager = cm ?: return null
        return runCatching {
            @Suppress("DEPRECATION")
            manager.allNetworks
                .mapNotNull { n -> manager.getNetworkCapabilities(n)?.takeIf(::isUsablePhysical)?.let { n to score(it) } }
                .maxByOrNull { it.second }
                ?.first
        }.getOrNull()?.also {
            bestNetwork = it
            runCatching { Native.setPhysicalNetwork(it.networkHandle) }
        }
    }

    private fun isFakeIp(addr: InetAddress): Boolean {
        val b = addr.address
        if (b.size == 4) {
            val b0 = b[0].toInt() and 0xFF
            val b1 = b[1].toInt() and 0xFF
            return (b0 == 198 && (b1 == 18 || b1 == 19)) || b0 == 28
        }
        if (b.size == 16) {
            val b0 = b[0].toInt() and 0xFF
            val b1 = b[1].toInt() and 0xFF
            val b2 = b[2].toInt() and 0xFF
            return b0 == 0xFC && b1 == 0x00 && (b2 and 0xC0) == 0x00
        }
        return false
    }

    /** OkHttp 专用的物理网卡直连 DNS（绕过 Clash VPN Fake-IP 劫持） */
    val dns: Dns = object : Dns {
        override fun lookup(hostname: String): List<InetAddress> {
            val net = current()
            val resolved = if (net != null) {
                runCatching { net.getAllByName(hostname).toList() }.getOrNull()
            } else {
                null
            } ?: InetAddress.getAllByName(hostname).toList()
            val filtered = resolved.filterNot(::isFakeIp)
            return filtered.ifEmpty { resolved }
        }
    }

    /** OkHttp 专用的动态物理网络 SocketFactory（随 Wi-Fi / 蜂窝切换实时生效） */
    val socketFactory: SocketFactory = object : SocketFactory() {
        private fun delegate(): SocketFactory = current()?.socketFactory ?: getDefault()

        override fun createSocket(): Socket = delegate().createSocket()

        @Throws(IOException::class)
        override fun createSocket(host: String, port: Int): Socket = delegate().createSocket(host, port)

        @Throws(IOException::class)
        override fun createSocket(host: String, port: Int, localHost: InetAddress, localPort: Int): Socket =
            delegate().createSocket(host, port, localHost, localPort)

        @Throws(IOException::class)
        override fun createSocket(host: InetAddress, port: Int): Socket = delegate().createSocket(host, port)

        @Throws(IOException::class)
        override fun createSocket(address: InetAddress, port: Int, localAddress: InetAddress, localPort: Int): Socket =
            delegate().createSocket(address, port, localAddress, localPort)
    }

    /** 打开强制直连（跳过系统 HTTP/SOCKS 代理并优先走非 VPN 物理网络）的 HttpURLConnection */
    fun openConnection(url: URL): HttpURLConnection {
        val net = current()
        if (net != null) {
            runCatching {
                return net.openConnection(url, Proxy.NO_PROXY) as HttpURLConnection
            }
        }
        return url.openConnection(Proxy.NO_PROXY) as HttpURLConnection
    }
}
