package app.airhand.android.core

import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder

/**
 * 统一二维码配对 / 分享配置码编解码（与桌面端 `client/src/lib/qrInvite.ts` 保持 100% 互通）：
 * * `airhand://server?addr=...&fp=...&name=...`
 * * `airhand://device?code=123456&pairing=654321&name=...&server=...&fp=...`
 * * `airhand://webdav?url=...&user=...&pass=...&file=...`
 * * `airhand://scandrop?url=...`
 * * `https://.../?room=<id>#k=<key>`（ScanDrop 房间直连）
 */
sealed interface AirhandInvite {
    data class Server(val addr: String, val fp: String = "", val name: String? = null) : AirhandInvite
    data class Device(
        val code: String,
        val pairing: String? = null,
        val name: String? = null,
        val server: String? = null,
        val fp: String? = null,
        val sdRoom: String? = null,
        val sdKey: String? = null,
    ) : AirhandInvite

    data class AuthQr(val qrId: String) : AirhandInvite

    data class WebDav(
        val url: String,
        val username: String? = null,
        val password: String? = null,
        val remoteFile: String? = null,
    ) : AirhandInvite

    data class ScanDropServer(val url: String) : AirhandInvite
    data class ScanDropRoom(
        val url: String,
        val roomId: String,
        val baseUrl: String = "",
        val keyB64: String = "",
        val accountRoom: Boolean = false,
    ) : AirhandInvite
}

object QrInvite {
    private fun enc(s: String): String = URLEncoder.encode(s, "UTF-8").replace("+", "%20")
    private fun dec(s: String): String = runCatching { URLDecoder.decode(s, "UTF-8") }.getOrDefault(s)

    private fun cleanName(s: String?, maxLen: Int = 64): String? =
        s?.filter { !it.isISOControl() }?.trim()?.take(maxLen)?.trim()?.takeIf { it.isNotEmpty() }

    private fun normFp(fp: String?): String =
        fp.orEmpty().filter { it.isDigit() || it.lowercaseChar() in 'a'..'f' }.lowercase()
            .takeIf { it.length == 64 }.orEmpty()

    fun formatServer(addr: String, fp: String = "", name: String? = null): String {
        val cleanAddr = addr.trim()
        require(cleanAddr.isNotEmpty()) { "Server address is empty" }
        val sb = StringBuilder("airhand://server?addr=").append(enc(cleanAddr))
        val nfp = normFp(fp)
        if (nfp.isNotEmpty()) sb.append("&fp=").append(nfp)
        cleanName(name)?.let { sb.append("&name=").append(enc(it)) }
        return sb.toString()
    }

    fun formatDevice(
        code: String,
        pairing: String? = null,
        name: String? = null,
        server: String? = null,
        fp: String? = null,
        sdRoom: String? = null,
        sdKey: String? = null,
    ): String {
        val cleanCode = Code.parse(code) ?: throw IllegalArgumentException("Invalid 6-digit code")
        val sb = StringBuilder("airhand://device?code=").append(cleanCode)
        val cleanPairing = pairing?.filter(Char::isDigit)?.takeIf { it.length == 6 }
        if (cleanPairing != null) sb.append("&pairing=").append(cleanPairing)
        cleanName(name)?.let { sb.append("&name=").append(enc(it)) }
        server?.trim()?.takeIf { it.isNotEmpty() }?.let { sb.append("&server=").append(enc(it)) }
        val nfp = normFp(fp)
        if (nfp.isNotEmpty()) sb.append("&fp=").append(nfp)
        val cleanRoom = sdRoom?.trim()?.lowercase().orEmpty()
        val cleanKey = sdKey?.trim()?.trimEnd('=').orEmpty()
        if (cleanRoom.matches(Regex("""^[a-z0-9_-]{4,32}$""")) && cleanKey.matches(Regex("""^[A-Za-z0-9_-]{32,64}$"""))) {
            sb.append("&sr=").append(enc(cleanRoom)).append("&sk=").append(enc(cleanKey))
        }
        return sb.toString()
    }

    fun formatWebDav(
        url: String,
        username: String = "",
        password: String = "",
        remoteFile: String = "",
    ): String {
        val cleanUrl = url.trim()
        require(cleanUrl.startsWith("http://", ignoreCase = true) || cleanUrl.startsWith("https://", ignoreCase = true)) {
            "Invalid WebDAV URL"
        }
        val sb = StringBuilder("airhand://webdav?url=").append(enc(cleanUrl))
        if (username.trim().isNotEmpty()) sb.append("&user=").append(enc(username.trim()))
        if (password.isNotEmpty()) sb.append("&pass=").append(enc(password))
        if (remoteFile.trim().isNotEmpty()) sb.append("&file=").append(enc(remoteFile.trim()))
        return sb.toString()
    }

    fun formatScanDropServer(url: String): String {
        val cleanUrl = url.trim()
        require(cleanUrl.startsWith("http://", ignoreCase = true) || cleanUrl.startsWith("https://", ignoreCase = true)) {
            "Invalid ScanDrop URL"
        }
        return "airhand://scandrop?url=${enc(cleanUrl)}"
    }

    fun parse(rawInput: String?): AirhandInvite? {
        val raw = rawInput?.trim().orEmpty()
        if (raw.isEmpty()) return null

        if (raw.startsWith("airhand://", ignoreCase = true)) {
            val withoutHash = raw.substringBefore('#')
            val body = withoutHash.substring("airhand://".length)
            val qIdx = body.indexOf('?')
            val target = (if (qIdx >= 0) body.substring(0, qIdx) else body).trimEnd('/').lowercase()
            val query = if (qIdx >= 0) body.substring(qIdx + 1) else ""
            val params = parseQuery(query)
            return when (target) {
                "server" -> {
                    val addr = params["addr"]?.trim().orEmpty()
                    if (addr.isEmpty()) null
                    else AirhandInvite.Server(addr, normFp(params["fp"]), cleanName(params["name"]))
                }
                "device" -> {
                    val code = Code.parse(params["code"] ?: return null) ?: return null
                    val pairing = params["pairing"]?.filter(Char::isDigit)?.takeIf { it.length == 6 }
                    val server = params["server"]?.trim()?.takeIf { it.isNotEmpty() }
                    val fp = normFp(params["fp"]).takeIf { it.isNotEmpty() }
                    val sr = params["sr"]?.trim()?.lowercase().orEmpty()
                    val sk = params["sk"]?.trim()?.trimEnd('=').orEmpty()
                    val hasDrop = sr.matches(Regex("""^[a-z0-9_-]{4,32}$""")) && sk.matches(Regex("""^[A-Za-z0-9_-]{32,64}$"""))
                    AirhandInvite.Device(
                        code = code,
                        pairing = pairing,
                        name = cleanName(params["name"]),
                        server = server,
                        fp = fp,
                        sdRoom = if (hasDrop) sr else null,
                        sdKey = if (hasDrop) sk else null,
                    )
                }
                "auth" -> {
                    val qrId = params["id"]?.trim().orEmpty()
                    if (qrId.matches(Regex("""^[A-Za-z0-9_-]{16,64}$"""))) AirhandInvite.AuthQr(qrId) else null
                }
                "webdav" -> {
                    val url = params["url"]?.trim().orEmpty()
                    if (!url.startsWith("http://", ignoreCase = true) && !url.startsWith("https://", ignoreCase = true)) null
                    else AirhandInvite.WebDav(
                        url = url,
                        username = params["user"],
                        password = params["pass"],
                        remoteFile = params["file"]?.trim()?.takeIf { it.isNotEmpty() },
                    )
                }
                "scandrop" -> {
                    val url = params["url"]?.trim().orEmpty()
                    if (!url.startsWith("http://", ignoreCase = true) && !url.startsWith("https://", ignoreCase = true)) null
                    else AirhandInvite.ScanDropServer(url)
                }
                else -> null
            }
        }

        if (raw.startsWith("http://", ignoreCase = true) || raw.startsWith("https://", ignoreCase = true)) {
            val uri = runCatching { URI(raw) }.getOrNull() ?: return null
            val params = parseQuery(uri.rawQuery.orEmpty())
            val room = params["room"]?.trim()?.lowercase().orEmpty()
            val frag = uri.rawFragment.orEmpty()
            val fragParams = parseQuery(frag)
            val keyB64 = fragParams["k"]?.trim().orEmpty()
            if (room.isNotEmpty() && keyB64.isNotEmpty()) {
                val noFrag = raw.substringBefore('#')
                val noQuery = noFrag.substringBefore('?')
                val baseUrl = if (noQuery.endsWith('/')) noQuery else "$noQuery/"
                return AirhandInvite.ScanDropRoom(
                    raw,
                    room,
                    baseUrl,
                    keyB64,
                    accountRoom = params["account"] == "1",
                )
            }
        }
        return null
    }

    private fun parseQuery(query: String): Map<String, String> {
        if (query.isEmpty()) return emptyMap()
        val out = LinkedHashMap<String, String>()
        for (pair in query.split('&')) {
            if (pair.isEmpty()) continue
            val eq = pair.indexOf('=')
            val k = dec(if (eq >= 0) pair.substring(0, eq) else pair)
            val v = if (eq >= 0) dec(pair.substring(eq + 1)) else ""
            out[k] = v
        }
        return out
    }
}
