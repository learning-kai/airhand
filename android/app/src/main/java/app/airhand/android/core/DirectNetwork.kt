package app.airhand.android.core

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.util.Log
import okhttp3.Dns
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import java.net.HttpURLConnection
import java.net.Inet4Address
import java.net.InetAddress
import java.net.Proxy
import java.net.Socket
import java.net.URL
import java.util.concurrent.ConcurrentHashMap
import javax.net.SocketFactory

internal data class PhysicalRoute(
    val handle: Long,
    val score: Int,
    val captive: Boolean,
    val cellular: Boolean,
)

internal fun choosePhysicalRoute(routes: Collection<PhysicalRoute>, current: Long?): Long? {
    val best = routes.minWithOrNull(
        compareBy<PhysicalRoute> { it.captive }.thenByDescending { it.score }.thenBy { it.handle },
    ) ?: return null
    val active = routes.firstOrNull { it.handle == current } ?: return best.handle
    // A change in VALIDATED alone is worth 15. Prefer a working local network
    // over cellular even where the system's internet check is unavailable.
    if (active.captive != best.captive || active.cellular != best.cellular) return best.handle
    return if (best.score - active.score >= 20) best.handle else active.handle
}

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

    @Volatile
    private var cm: ConnectivityManager? = null

    private val candidates = ConcurrentHashMap<Network, NetworkCapabilities>()
    private val vpnNetworks = ConcurrentHashMap<Network, NetworkCapabilities>()

    @Volatile
    private var bestNetwork: Network? = null

    @Volatile
    private var lastNativeHandle = 0L

    @Volatile
    private var lastLinkInfoJson = ""

    fun install(context: Context, onPhysicalChanged: (() -> Unit)? = null) {
        val manager = context.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            ?: return
        cm = manager
        refreshSnapshot(manager)

        val physReq = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .build()

        runCatching {
            manager.registerNetworkCallback(
                physReq,
                object : ConnectivityManager.NetworkCallback() {
                    override fun onAvailable(network: Network) {
                        manager.getNetworkCapabilities(network)?.let { candidates[network] = it }
                        recompute(manager, onPhysicalChanged)
                    }

                    override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                        candidates[network] = caps
                        recompute(manager, onPhysicalChanged)
                    }

                    override fun onLinkPropertiesChanged(network: Network, linkProperties: LinkProperties) {
                        syncLinkInfo(manager, onPhysicalChanged)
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

        val vpnReq = NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_VPN)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .build()

        runCatching {
            manager.registerNetworkCallback(
                vpnReq,
                object : ConnectivityManager.NetworkCallback() {
                    override fun onAvailable(network: Network) {
                        manager.getNetworkCapabilities(network)?.let { vpnNetworks[network] = it }
                        recompute(manager, onPhysicalChanged)
                    }

                    override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                        vpnNetworks[network] = caps
                        recompute(manager, onPhysicalChanged)
                    }

                    override fun onLinkPropertiesChanged(network: Network, linkProperties: LinkProperties) {
                        syncLinkInfo(manager, onPhysicalChanged)
                    }

                    override fun onLost(network: Network) {
                        vpnNetworks.remove(network)
                        recompute(manager, onPhysicalChanged)
                    }
                },
            )
        }.onFailure {
            Log.w(TAG, "registerNetworkCallback(VPN) failed: $it")
        }
    }

    @Synchronized
    private fun refreshSnapshot(manager: ConnectivityManager) {
        runCatching {
            val seen = LinkedHashSet<Network>()
            manager.activeNetwork?.let { seen.add(it) }
            @Suppress("DEPRECATION")
            for (net in manager.allNetworks) seen.add(net)
            for (net in seen) {
                val caps = manager.getNetworkCapabilities(net) ?: continue
                if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                    vpnNetworks[net] = caps
                } else if (isUsablePhysical(caps)) {
                    candidates[net] = caps
                }
            }
        }
        recompute(manager, null)
    }

    @Synchronized
    private fun syncLinkInfo(manager: ConnectivityManager, onLinkChanged: (() -> Unit)? = null) {
        if (pushLinkInfoLocked(manager)) {
            onLinkChanged?.invoke()
        }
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

    @Synchronized
    private fun recompute(manager: ConnectivityManager, onPhysicalChanged: (() -> Unit)?) {
        val routes = candidates.mapNotNull { (network, caps) ->
            if (!isUsablePhysical(caps)) return@mapNotNull null
            network to PhysicalRoute(
                network.networkHandle,
                score(caps),
                caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL),
                caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR),
            )
        }
        val prevPhysicalHandle = bestNetwork?.networkHandle ?: 0L
        val nextPhysicalHandle = choosePhysicalRoute(routes.map { it.second }, prevPhysicalHandle) ?: 0L
        bestNetwork = routes.firstOrNull { it.second.handle == nextPhysicalHandle }?.first

        // 仅在存在活动 VPN（如 Clash/sing-box/Tailscale）时绑定 android_setsocknetwork，
        // 无 VPN 时保持 0（系统默认路由），彻底避免平板休眠唤醒/Wi-Fi 漫游后 socket 钉死过期 netId 退回中继。
        val activeCaps = runCatching { manager.getNetworkCapabilities(manager.activeNetwork) }.getOrNull()
        val hasActiveVpn = vpnNetworks.isNotEmpty() ||
            (activeCaps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true)
        val nextNativeHandle = if (hasActiveVpn) nextPhysicalHandle else 0L

        val addressesChanged = pushLinkInfoLocked(manager)

        val prevNativeHandle = lastNativeHandle
        if (prevNativeHandle != nextNativeHandle) {
            lastNativeHandle = nextNativeHandle
            runCatching { Native.setPhysicalNetwork(nextNativeHandle) }
            Log.i(
                TAG,
                "Android physical direct network handle: $prevNativeHandle -> $nextNativeHandle " +
                    "(vpn=$hasActiveVpn, physical=$nextPhysicalHandle)",
            )
            onPhysicalChanged?.invoke()
        } else if (nextPhysicalHandle != 0L && (prevPhysicalHandle != nextPhysicalHandle || addressesChanged)) {
            Log.i(TAG, "Android physical route switched: $prevPhysicalHandle -> $nextPhysicalHandle")
            onPhysicalChanged?.invoke()
        }
    }

    private fun pushLinkInfoLocked(manager: ConnectivityManager): Boolean {
        val addrsJson = JSONArray()
        val gatewaysJson = JSONArray()
        val seenIps = HashSet<String>()

        val physNet = bestNetwork ?: manager.activeNetwork?.takeIf { net ->
            val caps = runCatching { manager.getNetworkCapabilities(net) }.getOrNull()
            caps != null && !caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
        }
        if (physNet != null) {
            val lp = runCatching { manager.getLinkProperties(physNet) }.getOrNull()
            if (lp != null) {
                val ifaceName = lp.interfaceName?.takeIf { it.isNotBlank() } ?: "wlan0"
                var firstPrivateV4: String? = null
                for (la in lp.linkAddresses) {
                    val addr = la.address ?: continue
                    if (addr.isLoopbackAddress || addr.isLinkLocalAddress ||
                        addr.isAnyLocalAddress || addr.isMulticastAddress || isFakeIp(addr)
                    ) {
                        continue
                    }
                    val ipStr = (addr.hostAddress ?: continue).substringBefore('%')
                    if (!seenIps.add(ipStr)) continue
                    addrsJson.put(
                        JSONObject()
                            .put("ip", ipStr)
                            .put("prefix", la.prefixLength)
                            .put("p2p", false)
                            .put("name", ifaceName),
                    )
                    if (addr is Inet4Address && firstPrivateV4 == null && isPrivateLanV4(addr)) {
                        firstPrivateV4 = ipStr
                    }
                }
                if (firstPrivateV4 != null) {
                    for (route in lp.routes) {
                        val gw = route.gateway as? Inet4Address ?: continue
                        if (!route.isDefaultRoute) continue
                        if (gw.isAnyLocalAddress || gw.isLoopbackAddress || isFakeIp(gw)) continue
                        val gwStr = gw.hostAddress ?: continue
                        gatewaysJson.put(
                            JSONObject()
                                .put("lan", firstPrivateV4)
                                .put("gw", gwStr),
                        )
                        break
                    }
                }
            }
        }

        val vpnSet = LinkedHashSet<Network>(vpnNetworks.keys)
        manager.activeNetwork?.let { net ->
            val caps = runCatching { manager.getNetworkCapabilities(net) }.getOrNull()
            if (caps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true) vpnSet.add(net)
        }
        for (vpnNet in vpnSet) {
            val lp = runCatching { manager.getLinkProperties(vpnNet) }.getOrNull() ?: continue
            val ifaceName = lp.interfaceName?.takeIf { it.isNotBlank() } ?: "tailscale0"
            for (la in lp.linkAddresses) {
                val addr = la.address ?: continue
                if (!isTailscaleAddress(addr)) continue
                val ipStr = (addr.hostAddress ?: continue).substringBefore('%')
                if (!seenIps.add(ipStr)) continue
                addrsJson.put(
                    JSONObject()
                        .put("ip", ipStr)
                        .put("prefix", la.prefixLength)
                        .put("p2p", true)
                        .put("name", ifaceName),
                )
            }
        }

        val payload = JSONObject()
            .put("addrs", addrsJson)
            .put("gateways", gatewaysJson)
            .toString()
        if (payload == lastLinkInfoJson) return false
        lastLinkInfoJson = payload
        runCatching { Native.setAndroidLinkInfo(payload) }
        Log.i(TAG, "Android link info synced: addrs=${addrsJson.length()}, gateways=${gatewaysJson.length()}")
        return true
    }

    private fun isPrivateLanV4(addr: Inet4Address): Boolean {
        val b = addr.address
        val b0 = b[0].toInt() and 0xFF
        val b1 = b[1].toInt() and 0xFF
        return b0 == 10 || (b0 == 172 && b1 in 16..31) || (b0 == 192 && b1 == 168)
    }

    private fun isTailscaleAddress(addr: InetAddress): Boolean {
        val b = addr.address
        if (b.size == 4) {
            val b0 = b[0].toInt() and 0xFF
            val b1 = b[1].toInt() and 0xFF
            return b0 == 100 && (b1 and 0xC0) == 64
        }
        if (b.size == 16) {
            return (b[0].toInt() and 0xFF) == 0xFD &&
                (b[1].toInt() and 0xFF) == 0x7A &&
                (b[2].toInt() and 0xFF) == 0x11 &&
                (b[3].toInt() and 0xFF) == 0x5C &&
                (b[4].toInt() and 0xFF) == 0xA1 &&
                (b[5].toInt() and 0xFF) == 0xE0
        }
        return false
    }

    /** 当前最优非 VPN 物理网络（若未知则实时回查一次） */
    fun current(): Network? {
        bestNetwork?.let { return it }
        refreshSnapshot(cm ?: return null)
        return bestNetwork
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
