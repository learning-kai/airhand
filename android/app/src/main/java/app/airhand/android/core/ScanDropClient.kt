package app.airhand.android.core

import android.content.Context
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.util.Log
import android.widget.Toast
import app.airhand.android.AirhandApp
import app.airhand.android.BuildConfig
import app.airhand.android.R
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.net.URLEncoder
import java.security.SecureRandom
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * ScanDrop 纯 Kotlin 加密与帧打包工具（与桌面端 `client/src-tauri/src/scandrop.rs` 字节级兼容，且不依赖 Android 专有 API，便于 JVM 单测）。
 */
object ScanDropCrypto {
    private const val URL_ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    private val DECODE_TABLE = IntArray(128) { -1 }.apply {
        URL_ALPHABET.forEachIndexed { idx, ch -> this[ch.code] = idx }
        this['+'.code] = 62
        this['/'.code] = 63
    }
    private val rng = SecureRandom()

    fun encodeBase64Url(data: ByteArray): String {
        val sb = StringBuilder((data.size * 4 + 2) / 3)
        var i = 0
        while (i < data.size) {
            val b0 = data[i++].toInt() and 0xFF
            val has1 = i < data.size
            val b1 = if (has1) data[i++].toInt() and 0xFF else 0
            val has2 = i < data.size
            val b2 = if (has2) data[i++].toInt() and 0xFF else 0
            sb.append(URL_ALPHABET[b0 ushr 2])
            sb.append(URL_ALPHABET[((b0 and 0x03) shl 4) or (b1 ushr 4)])
            if (has1) sb.append(URL_ALPHABET[((b1 and 0x0F) shl 2) or (b2 ushr 6)])
            if (has2) sb.append(URL_ALPHABET[b2 and 0x3F])
        }
        return sb.toString()
    }

    fun decodeBase64Url(input: String): ByteArray {
        val clean = input.trim().trimEnd('=')
        val out = ByteArrayOutputStream((clean.length * 3) / 4)
        var acc = 0
        var bits = 0
        for (ch in clean) {
            if (ch.isWhitespace()) continue
            val code = ch.code
            val v = if (code in 0..127) DECODE_TABLE[code] else -1
            require(v >= 0) { "Invalid base64url char: $ch" }
            acc = (acc shl 6) or v
            bits += 6
            if (bits >= 8) {
                bits -= 8
                out.write((acc ushr bits) and 0xFF)
            }
        }
        return out.toByteArray()
    }

    fun randomRoomId(): String {
        val chars = "abcdefghjkmnpqrstuvwxyz23456789"
        return buildString(8) {
            repeat(8) { append(chars[rng.nextInt(chars.length)]) }
        }
    }

    fun randomKey(): ByteArray = ByteArray(32).also { rng.nextBytes(it) }

    fun encryptBytes(key: ByteArray, plain: ByteArray): Pair<ByteArray, ByteArray> {
        val iv = ByteArray(12).also { rng.nextBytes(it) }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, iv))
        val ct = cipher.doFinal(plain)
        return iv to ct
    }

    fun decryptBytes(key: ByteArray, iv: ByteArray, ct: ByteArray): ByteArray {
        require(iv.size == 12) { "Invalid IV length ${iv.size}" }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, iv))
        return cipher.doFinal(ct)
    }

    fun encryptPayloadJson(key: ByteArray, plain: ByteArray): JSONObject {
        val (iv, ct) = encryptBytes(key, plain)
        return JSONObject()
            .put("enc", true)
            .put("iv", encodeBase64Url(iv))
            .put("data", encodeBase64Url(ct))
    }

    fun decryptPayloadJson(key: ByteArray, payload: JSONObject): ByteArray {
        require(payload.optBoolean("enc", false)) { "Plaintext payload refused (E2EE required)" }
        val iv = decodeBase64Url(payload.getString("iv"))
        val ct = decodeBase64Url(payload.getString("data"))
        return decryptBytes(key, iv, ct)
    }

    /** `[2B idLen BE][idBytes UTF-8][4B chunkIndex BE][1B ivLen=12][12B ivBytes][ciphertext+tag]` */
    fun packChunkFrame(transferId: String, chunkIndex: Int, iv: ByteArray, cipher: ByteArray): ByteArray {
        val idBytes = transferId.toByteArray(Charsets.UTF_8)
        val out = ByteArray(2 + idBytes.size + 4 + 1 + iv.size + cipher.size)
        var off = 0
        out[off++] = ((idBytes.size ushr 8) and 0xFF).toByte()
        out[off++] = (idBytes.size and 0xFF).toByte()
        System.arraycopy(idBytes, 0, out, off, idBytes.size)
        off += idBytes.size
        out[off++] = ((chunkIndex ushr 24) and 0xFF).toByte()
        out[off++] = ((chunkIndex ushr 16) and 0xFF).toByte()
        out[off++] = ((chunkIndex ushr 8) and 0xFF).toByte()
        out[off++] = (chunkIndex and 0xFF).toByte()
        out[off++] = (iv.size and 0xFF).toByte()
        System.arraycopy(iv, 0, out, off, iv.size)
        off += iv.size
        System.arraycopy(cipher, 0, out, off, cipher.size)
        return out
    }

    data class ChunkFrame(
        val transferId: String,
        val chunkIndex: Int,
        val iv: ByteArray,
        val cipher: ByteArray,
    )

    fun unpackChunkFrame(buf: ByteArray): ChunkFrame {
        require(buf.size >= 7) { "Chunk frame too short" }
        val idLen = ((buf[0].toInt() and 0xFF) shl 8) or (buf[1].toInt() and 0xFF)
        var off = 2
        val idEnd = off + idLen
        require(buf.size >= idEnd + 5) { "Truncated chunk header" }
        val id = String(buf, off, idLen, Charsets.UTF_8)
        off = idEnd
        val idx = ((buf[off].toInt() and 0xFF) shl 24) or
            ((buf[off + 1].toInt() and 0xFF) shl 16) or
            ((buf[off + 2].toInt() and 0xFF) shl 8) or
            (buf[off + 3].toInt() and 0xFF)
        off += 4
        val ivLen = buf[off++].toInt() and 0xFF
        require(buf.size >= off + ivLen) { "Truncated chunk IV" }
        val iv = buf.copyOfRange(off, off + ivLen)
        val cipher = buf.copyOfRange(off + ivLen, buf.size)
        return ChunkFrame(id, idx, iv, cipher)
    }

    fun matchesAccountInvite(invite: AirhandInvite.ScanDropRoom, roomId: String, key: String): Boolean {
        if (!invite.accountRoom || invite.roomId.trim().lowercase() != roomId) return false
        return java.security.MessageDigest.isEqual(
            invite.keyB64.trim().trimEnd('=').toByteArray(),
            key.trimEnd('=').toByteArray(),
        )
    }

    fun normalizeBaseUrl(rawUrl: String): String {
        val trimmed = rawUrl.trim()
        require(trimmed.isNotEmpty()) { "ScanDrop URL is empty" }
        val withScheme = if (trimmed.contains("://")) trimmed else "https://$trimmed"
        val noFrag = withScheme.substringBefore('#')
        val noQuery = noFrag.substringBefore('?')
        return if (noQuery.endsWith('/')) noQuery else "$noQuery/"
    }

    fun buildWsUrl(baseUrl: String, roomId: String, deviceName: String): String {
        val norm = normalizeBaseUrl(baseUrl)
        val wsBase = when {
            norm.startsWith("https://", ignoreCase = true) -> "wss://${norm.substring("https://".length)}"
            norm.startsWith("http://", ignoreCase = true) -> "ws://${norm.substring("http://".length)}"
            else -> throw IllegalArgumentException("Unsupported scheme: $baseUrl")
        }
        val encDev = URLEncoder.encode(deviceName.ifBlank { "Android" }, "UTF-8").replace("+", "%20")
        return "${wsBase}ws?room=${roomId.lowercase()}&device=$encDev&kind=mobile"
    }
}

/**
 * 原生 Android ScanDrop 端到端加密客户端：
 * * 扫描电脑端 ScanDrop 二维码后直接接入应用内房间（不再跳转外部浏览器），同时将服务地址写入本机设置；
 * * 支持双向收发任意格式文件、图片、文字与剪贴板；
 * * 收到的文件自动解密并落盘至 `下载/Airhand`，写入持久化 [TransferHistory]，支持一键打开与通知直达。
 */
/// 原生双向 ScanDrop 客户端（绑定直连物理网卡优先，若物理网卡握手不通自动回退系统默认路由，兼容代理与企业专网）：
class ScanDropClient(private val app: AirhandApp) {
    data class FileInvitation(
        val id: String, val sender: String, val name: String, val size: Long, val mime: String, val chunks: Int,
        val createdAtMs: Long = android.os.SystemClock.elapsedRealtime(),
    )
    data class State(
        val offers: List<FileInvitation> = emptyList(),
        val active: Boolean = false,
        val wsConnected: Boolean = false,
        val baseUrl: String = "",
        val roomId: String = "",
        val qrUrl: String = "",
        val accountRoom: Boolean = false,
        val peers: Map<String, String> = emptyMap(),
        val error: String? = null,
        val busyText: String? = null,
    ) {
        val peerCount: Int get() = peers.size
        val peerName: String? get() = peers.values.sorted().joinToString(", ").ifEmpty { null }
        val connected: Boolean get() = active && wsConnected && peers.isNotEmpty()
    }

    private val transfers = ScanDropTransfers()

    private val _state = MutableStateFlow(State())
    val state: StateFlow<State> = _state.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    /** 严格串行处理入站 WebSocket 帧，防止 file-start / 二进制分块 / file-end 在多线程 IO 上乱序竞态丢包 */
    private val rxDispatcher = Executors.newSingleThreadExecutor { r ->
        Thread(r, "scandrop-rx").apply { isDaemon = true }
    }.asCoroutineDispatcher()
    private val mainHandler = Handler(Looper.getMainLooper())
    private val httpDirect = OkHttpClient.Builder()
        .proxy(java.net.Proxy.NO_PROXY)
        .socketFactory(DirectNetwork.socketFactory)
        .dns(DirectNetwork.dns)
        .connectTimeout(5, TimeUnit.SECONDS)
        .readTimeout(0, TimeUnit.MILLISECONDS)
        .pingInterval(20, TimeUnit.SECONDS)
        .build()
    private val httpSystem = OkHttpClient.Builder()
        .proxy(java.net.Proxy.NO_PROXY)
        .connectTimeout(6, TimeUnit.SECONDS)
        .readTimeout(0, TimeUnit.MILLISECONDS)
        .pingInterval(20, TimeUnit.SECONDS)
        .build()

    private val sessionGen = AtomicInteger(0)

    @Volatile private var activeWs: WebSocket? = null
    @Volatile private var activeKey: ByteArray? = null
    @Volatile private var activeKeyB64: String = ""
    @Volatile private var accountRoom = false
    @Volatile private var accountRoomPaused = false
    @Volatile private var accountRelayAllowed = false

    /** Called on an IO dispatcher. The broker authenticates each account before returning its room. */
    fun refreshAccountRoom() {
        val generation = sessionGen.get()
        if (accountRoomPaused || (!accountRoom && activeRoomId.isNotEmpty())) return
        val accountScope = app.account.syncScope
        val token = app.account.currentToken() ?: return
        loadAccountRoom(token, accountScope, generation, null)
    }

    /** An invite can arrive before the initial account-room lookup finishes. */
    private fun loadAccountRoom(
        token: String,
        accountScope: Any,
        generation: Int,
        invite: AirhandInvite.ScanDropRoom?,
    ): String? {
        val unavailable = app.getString(R.string.qr_account_room_unavailable)
        val raw = Native.accountTransferRoom(token) ?: return unavailable
        val credentials = runCatching { JSONObject(raw) }.getOrNull() ?: return unavailable
        val id = credentials.optString("id")
        val key = credentials.optString("key").trimEnd('=')
        val ticket = credentials.optString("wsTicket")
        if (ticket.isBlank() || id.length != 32 || key.isBlank()) return unavailable
        if (invite != null && !ScanDropCrypto.matchesAccountInvite(invite, id, key)) {
            return app.getString(R.string.qr_account_room_other_account)
        }
        synchronized(this) {
            if (app.account.syncScope !== accountScope || app.account.currentToken() != token) return unavailable
            val base = runCatching { ScanDropCrypto.normalizeBaseUrl(app.settings.value.scandropUrl) }.getOrNull()
                ?: return unavailable
            val sameRoom = accountRoom && activeRoomId == id && activeKeyB64 == key && activeBaseUrl == base
            if (sessionGen.get() != generation) return if (sameRoom) null else unavailable
            val bytes = runCatching { ScanDropCrypto.decodeBase64Url(key) }.getOrNull() ?: return unavailable
            if (bytes.size != 32) return unavailable
            accountRelayAllowed = credentials.optBoolean("relayAllowed", false)
            if (sameRoom) {
                bytes.fill(0)
                return null
            }
            activeKeyB64 = key
            accountRoom = true
            accountRoomPaused = false
            val qrUrl = "${base}?room=$id&account=1#k=$key"
            startRoomLocked(base, id, bytes, key.take(8), qrUrl, ticket)
        }
        return null
    }

    @Volatile private var activeKeyFp: String = ""
    @Volatile private var activeBaseUrl: String = ""
    @Volatile private var activeRoomId: String = ""
    @Volatile private var activeQrUrl: String = ""
    @Volatile private var selfClientId: String? = null
    @Volatile private var reconnectJob: Job? = null
    private var reconnectAttempt = 0

    private var peersMap: Map<String, String> = emptyMap()
    private val sameMachinePeers = mutableSetOf<String>()
    private val installationIdentity: String by lazy {
        android.provider.Settings.Secure.getString(app.contentResolver, android.provider.Settings.Secure.ANDROID_ID)
            ?.takeIf { it.isNotBlank() } ?: app.settings.identity()
    }

    private fun machineTag(): String {
        val key = activeKey ?: return ""
        val prefix = "yunshu/scandrop/machine/v1\u0000$activeRoomId\u0000$installationIdentity"
        val hash = java.security.MessageDigest.getInstance("SHA-256")
        hash.update(prefix.toByteArray(Charsets.UTF_8))
        return ScanDropCrypto.encodeBase64Url(hash.digest(key))
    }
    private val rtc = ScanDropRtc(
        app,
        scope = CoroutineScope(scope.coroutineContext + rxDispatcher),
        lock = this,
        sendSignal = { signal -> activeWs?.send(signal.toString()) },
        onMessage = { peerId, binary, bytes ->
            val ws = activeWs
            val gen = sessionGen.get()
            if (ws != null) scope.launch(rxDispatcher) {
                if (binary) handleBinaryMessage(ws, gen, bytes, peerId)
                else handleTextMessage(ws, gen, String(bytes, Charsets.UTF_8), peerId)
            }
        },
    )

    init {
        scope.launch {
            while (true) {
                delay(OFFER_EXPIRY_SWEEP_MS)
                synchronized(this@ScanDropClient) {
                    val now = android.os.SystemClock.elapsedRealtime()
                    val ws = activeWs
                    val expiredOffers = transfers.offers.values
                        .filter { now - it.createdAtMs >= OFFER_TTL_MS }
                    expiredOffers.forEach { offer ->
                        transfers.offers.remove(offer.id)
                        if (ws != null && offer.sender in peersMap) {
                            sendToPeer(ws, offer.sender, JSONObject()
                                .put("type", "file-decline")
                                .put("transferId", offer.id))
                        }
                    }
                    val expiredIncoming = transfers.incoming.values
                        .filter { now - it.lastProgressMs >= RECEIVE_TIMEOUT_MS }
                    expiredIncoming.forEach { incoming ->
                        transfers.incoming.remove(incoming.offer.id, incoming)
                        incoming.discard()
                        if (ws != null && incoming.offer.sender in peersMap) {
                            sendToPeer(ws, incoming.offer.sender, JSONObject()
                                .put("type", "file-decline")
                                .put("transferId", incoming.offer.id))
                        }
                    }
                    if (expiredOffers.isNotEmpty() || expiredIncoming.isNotEmpty()) {
                        publishPeers()
                        TransferNotification.refresh(app)
                    }
                }
            }
        }
    }

    private fun publishPeers() {
        _state.value = _state.value.copy(peers = peersMap, offers = transfers.offers.values.toList())
    }

    private fun updatePeers(ws: WebSocket, next: Map<String, String>) {
        val previous = peersMap
        peersMap = next
        transfers.retainPeers(next.keys)
        for (id in previous.keys - next.keys) rtc.closePeer(id)
        for (id in next.keys - previous.keys) {
            sendCryptoHello(ws, to = id, reply = false)
            rtc.peerJoined(id, selfClientId.orEmpty())
        }
        publishPeers()
        TransferNotification.refresh(app)
    }

    private fun clearRoomPeers() {
        selfClientId = null
        peersMap = emptyMap()
        sameMachinePeers.clear()
        transfers.retainPeers(emptySet())
        rtc.closeAll()
    }

    fun decideDownload(offer: FileInvitation, accept: Boolean) {
        scope.launch(rxDispatcher) {
            synchronized(this@ScanDropClient) {
                if (transfers.offers[offer.id] !== offer) return@launch
                transfers.offers.remove(offer.id)
                publishPeers()
                val ws = activeWs ?: return@launch
                if (offer.sender !in peersMap) return@launch
                val permitted = accept && android.os.SystemClock.elapsedRealtime() - offer.createdAtMs < OFFER_TTL_MS
                val incoming = if (permitted) openIncoming(offer) else null
                if (incoming != null) transfers.incoming[offer.id] = incoming
                val reply = JSONObject()
                    .put("type", if (incoming != null) "file-accept" else "file-decline")
                    .put("transferId", offer.id)
                    .put("chunkAcks", true)
                if (!sendToPeer(ws, offer.sender, reply) && incoming != null) {
                    transfers.incoming.remove(offer.id)
                    incoming.discard()
                }
            }
        }
    }

    private fun openIncoming(offer: FileInvitation): ScanDropTransfers.IncomingFile? {
        var temp: File? = null
        return try {
            temp = File.createTempFile("rx-", ".part", rxTempDir())
            ScanDropTransfers.IncomingFile(offer, temp, FileOutputStream(temp)).also {
                it.lastProgressMs = android.os.SystemClock.elapsedRealtime()
            }
        } catch (e: java.io.IOException) {
            temp?.delete()
            _state.value = _state.value.copy(error = app.getString(R.string.scandrop_receive_failed))
            null
        }
    }

    fun joinScannedRoom(invite: AirhandInvite.ScanDropRoom, onResult: (String?) -> Unit) {
        if (!invite.accountRoom) {
            onResult(joinRoom(invite))
            return
        }
        val accountScope = app.account.syncScope
        val token = app.account.currentToken()
        if (token == null) {
            onResult(app.getString(R.string.auth_login_required_toast))
            return
        }
        val generation = sessionGen.get()
        scope.launch {
            val error = loadAccountRoom(token, accountScope, generation, invite)
            mainHandler.post {
                if (app.account.syncScope !== accountScope || app.account.currentToken() != token) return@post
                if (error == null && (!accountRoom || !ScanDropCrypto.matchesAccountInvite(invite, activeRoomId, activeKeyB64))) return@post
                if (error != null && sessionGen.get() != generation) return@post
                onResult(error)
            }
        }
    }

    @Synchronized
    private fun joinRoom(invite: AirhandInvite.ScanDropRoom): String? {
        val keyBytes = runCatching { ScanDropCrypto.decodeBase64Url(invite.keyB64) }.getOrNull()
        if (keyBytes == null || keyBytes.size != 32) {
            return app.getString(R.string.scandrop_invalid_key)
        }
        val baseUrl = if (BuildConfig.LOCK_SERVERS && BuildConfig.DEFAULT_SCANDROP_URL.isNotBlank()) {
            runCatching { ScanDropCrypto.normalizeBaseUrl(BuildConfig.DEFAULT_SCANDROP_URL) }.getOrNull()
        } else {
            runCatching { ScanDropCrypto.normalizeBaseUrl(invite.baseUrl.ifBlank { invite.url }) }.getOrNull()
        } ?: return app.getString(R.string.qr_invalid)
        val roomId = invite.roomId.trim().lowercase()
        if (!roomId.matches(Regex("[a-z0-9_-]{1,32}"))) return app.getString(R.string.qr_invalid)

        // 自动将扫描到的 ScanDrop 服务地址写入本机设置（私有锁定版本除外）
        if (!BuildConfig.LOCK_SERVERS && app.settings.value.scandropUrl != baseUrl) {
            app.updateSettings(skipAutoSync = true) { it.copy(scandropUrl = baseUrl) }
        }
        val keyFp = invite.keyB64.take(8)
        accountRoom = false
        accountRelayAllowed = false
        activeKeyB64 = invite.keyB64.trim().trimEnd('=')
        startRoomLocked(baseUrl, roomId, keyBytes, keyFp, "${baseUrl}?room=$roomId#k=${invite.keyB64}")
        return null
    }

    /** 按 roomId + keyB64 加入对端 ScanDrop 房间（用于一码双联扫描设备配对二维码时同步连接快传） */
    @Synchronized
    fun joinRoomByCredentials(roomId: String, keyB64: String): String? {
        val rawBase = if (BuildConfig.LOCK_SERVERS && BuildConfig.DEFAULT_SCANDROP_URL.isNotBlank()) {
            BuildConfig.DEFAULT_SCANDROP_URL
        } else {
            app.settings.value.scandropUrl.ifBlank { BuildConfig.DEFAULT_SCANDROP_URL }
        }
        val baseUrl = runCatching { ScanDropCrypto.normalizeBaseUrl(rawBase) }.getOrNull()
            ?: return app.getString(R.string.qr_scandrop_need_url)
        val cleanRoom = roomId.trim().lowercase()
        val cleanKey = keyB64.trim().trimEnd('=')
        val qrUrl = "${baseUrl}?room=$cleanRoom#k=$cleanKey"
        return joinRoom(AirhandInvite.ScanDropRoom(qrUrl, cleanRoom, baseUrl, cleanKey))
    }

    /** 确保存在活跃 ScanDrop 房间并返回 `(roomId, keyB64)`（供本机一码双联配对码嵌入） */
    @Synchronized
    fun ensureRoomCredentials(): Pair<String, String>? {
        if (accountRoom) return null
        if (activeRoomId.isNotEmpty() && activeKeyB64.isNotEmpty()) {
            return activeRoomId to activeKeyB64
        }
        if (app.account.enabled) return null
        val err = createRoom()
        if (err != null) return null
        return if (activeRoomId.isNotEmpty() && activeKeyB64.isNotEmpty()) {
            activeRoomId to activeKeyB64
        } else null
    }

    /** Both QR entry points wait for the verified room, including during login. */
    suspend fun ensureRoomForShare(): String? {
        if (activeQrUrl.isNotBlank()) return null
        if (!app.account.enabled) return createRoom()
        val generation = sessionGen.get()
        val scope = app.account.syncScope
        val token = app.account.currentToken() ?: return app.getString(R.string.auth_login_required_toast)
        return withContext(Dispatchers.IO) { loadAccountRoom(token, scope, generation, null) }
    }

    @Synchronized
    private fun createRoom(): String? {
        if (activeQrUrl.isNotBlank()) return null
        val effectiveUrl = if (BuildConfig.LOCK_SERVERS && BuildConfig.DEFAULT_SCANDROP_URL.isNotBlank()) {
            BuildConfig.DEFAULT_SCANDROP_URL
        } else {
            app.settings.value.scandropUrl.ifBlank { BuildConfig.DEFAULT_SCANDROP_URL }
        }
        val baseUrl = runCatching { ScanDropCrypto.normalizeBaseUrl(effectiveUrl) }.getOrNull()
            ?: return app.getString(R.string.qr_scandrop_need_url)
        val roomId = ScanDropCrypto.randomRoomId()
        val keyBytes = ScanDropCrypto.randomKey()
        val keyB64 = ScanDropCrypto.encodeBase64Url(keyBytes)
        val keyFp = keyB64.take(8)
        val qrUrl = "${baseUrl}?room=$roomId#k=$keyB64"
        activeKeyB64 = keyB64
        startRoomLocked(baseUrl, roomId, keyBytes, keyFp, qrUrl)
        return null
    }

    @Synchronized
    fun disconnect(userInitiated: Boolean = false) {
        accountRoomPaused = userInitiated
        sessionGen.incrementAndGet()
        reconnectJob?.cancel()
        reconnectJob = null
        activeWs?.close(1000, "user disconnect")
        activeWs = null
        clearRoomPeers()
        activeKey?.fill(0)
        activeKey = null
        accountRoom = false
        accountRelayAllowed = false
        activeKeyB64 = ""
        activeKeyFp = ""
        activeBaseUrl = ""
        activeRoomId = ""
        activeQrUrl = ""
        _state.value = State()
        TransferNotification.refresh(app)
    }

    fun canSend(): Boolean = activeWs != null && activeKey != null && _state.value.connected

    @Synchronized
    fun sendText(text: String): Boolean {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return false
        val ws = activeWs ?: return false
        val key = activeKey ?: return false
        return runCatching {
            val payload = ScanDropCrypto.encryptPayloadJson(key, trimmed.toByteArray(Charsets.UTF_8))
            val msg = JSONObject()
                .put("type", "text")
                .put("payload", payload)
            val sent = peersMap.keys.map { sendToPeer(ws, it, msg) }.any { it }
            if (sent) {
                val isUrl = TransferHistory.isPureUrl(trimmed)
                TransferHistory.record(
                    kind = TransferHistory.Kind.TEXT,
                    outgoing = true,
                    title = app.getString(if (isUrl) R.string.transfer_hist_url else R.string.transfer_hist_text),
                    preview = trimmed.replace('\n', ' ').take(120),
                    source = TransferHistory.Source.SCANDROP,
                    fullText = trimmed,
                )
            }
            sent
        }.getOrDefault(false)
    }

    fun sendUris(context: Context, uris: List<Uri>, onDone: (Int) -> Unit = {}) {
        val ws = activeWs
        val peers = synchronized(this) { peersMap.keys.toList() }
        if (uris.isEmpty() || ws == null || peers.isEmpty()) {
            onDone(0)
            return
        }
        scope.launch {
            var okCount = 0
            for (uri in uris) {
                if (activeWs !== ws) break
                try {
                    if (sendSingleUri(context, uri, ws, peers)) okCount++
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    Log.w(TAG, "ScanDrop could not read shared file: ${e.javaClass.simpleName}")
                }
            }
            onDone(okCount)
        }
    }

    private suspend fun sendSingleUri(context: Context, uri: Uri, ws: WebSocket, peers: List<String>): Boolean {
        val key = synchronized(this) {
            if (activeWs !== ws || peers.none { it in peersMap }) return false
            activeKey ?: return false
        }

        var name = uri.lastPathSegment?.substringAfterLast('/') ?: "file"
        var size = -1L
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
            if (c.moveToFirst()) {
                c.getString(0)?.let { name = it }
                if (!c.isNull(1)) size = c.getLong(1)
            }
        }
        if (size < 0L) {
            runCatching {
                context.contentResolver.openAssetFileDescriptor(uri, "r")?.use { afd ->
                    if (afd.length >= 0) size = afd.length
                }
            }
        }
        val safeName = ClipFiles.sanitizeFilename(name)
        val mime = context.contentResolver.getType(uri)?.takeIf { it.isNotBlank() }
            ?: ClipFiles.inferMimeType(safeName)

        // A provider may only expose a stream. Stage it once for all recipients.
        val staged = if (size < 0L) File.createTempFile("tx-", ".part", rxTempDir()) else null
        return try {
            if (staged != null) {
                context.contentResolver.openInputStream(uri)?.use { input ->
                    staged.outputStream().use { out -> input.copyTo(out) }
                } ?: return false
                size = staged.length()
            }
            if (size > CHUNK_SIZE.toLong() * MAX_TOTAL_CHUNKS) return false
            val chunks = ((size + CHUNK_SIZE - 1) / CHUNK_SIZE).toInt()
            val tag = synchronized(this) {
                if (activeWs !== ws) return false
                machineTag()
            }
            val meta = JSONObject().put("senderMachine", tag).put("name", safeName)
                .put("size", size).put("mime", mime).put("totalChunks", chunks)
            val encrypted = ScanDropCrypto.encryptPayloadJson(key, meta.toString().toByteArray(Charsets.UTF_8))
            val sent = kotlinx.coroutines.coroutineScope {
                peers.map { peer ->
                    async {
                        val delivery = ScanDropTransfers.Delivery(peer, chunks)
                        sendFile(ws, delivery, encrypted, key, size) {
                            staged?.inputStream() ?: context.contentResolver.openInputStream(uri)
                        }
                    }
                }.awaitAll().any { it }
            }
            if (sent && activeWs === ws) {
                TransferHistory.record(
                    kind = if (mime.startsWith("image/")) TransferHistory.Kind.IMAGE else TransferHistory.Kind.FILE,
                    outgoing = true, title = safeName, preview = TransferHistory.formatSize(size),
                    source = TransferHistory.Source.SCANDROP, savedUri = uri.toString(), mimeType = mime, sizeBytes = size,
                )
            }
            sent
        } finally {
            staged?.delete()
        }
    }

    private suspend fun sendFile(
        ws: WebSocket,
        delivery: ScanDropTransfers.Delivery,
        meta: JSONObject,
        key: ByteArray,
        size: Long,
        openStream: () -> java.io.InputStream?,
    ): Boolean {
        val peer = delivery.peer
        val id = java.util.UUID.randomUUID().toString()
        fun message(type: String) = JSONObject().put("type", type).put("to", peer).put("transferId", id)
        var finished = false
        try {
            synchronized(this) {
                if (activeWs !== ws || peer !in peersMap) return false
                transfers.outgoing[id] = delivery
                rtc.ensureConnected(peer)
                if (!sendToPeer(ws, peer, message("file-offer").put("meta", meta))) return false
            }
            if (withTimeoutOrNull(OFFER_TTL_MS) { delivery.accepted.await() } != true) return false
            val stream = openStream() ?: return false
            java.io.DataInputStream(stream).use { input ->
                val buf = ByteArray(CHUNK_SIZE)
                var remaining = size
                var index = 0
                while (remaining > 0) {
                    if (!delivery.awaitProgress(index) || activeWs !== ws) return false
                    val n = minOf(remaining, CHUNK_SIZE.toLong()).toInt()
                    input.readFully(buf, 0, n)
                    val (iv, cipher) = ScanDropCrypto.encryptBytes(key, if (n == buf.size) buf else buf.copyOf(n))
                    val frame = ScanDropCrypto.encodeBase64Url(ScanDropCrypto.packChunkFrame(id, index, iv, cipher))
                    val chunk = message("file-chunk").put("frame", frame).toString()
                    if (!sendChunk(ws, peer, chunk)) return false
                    remaining -= n
                    index++
                }
                if (!delivery.awaitProgress(index, final = true)) return false
                finished = synchronized(this) { sendToPeer(ws, peer, message("file-end")) }
                return finished
            }
        } catch (_: java.io.IOException) {
            return false
        } catch (_: SecurityException) {
            return false
        } finally {
            synchronized(this) {
                if (transfers.outgoing.remove(id) != null && !finished) {
                    sendToPeer(ws, peer, message("file-decline"))
                }
            }
        }
    }

    private fun startRoomLocked(
        baseUrl: String,
        roomId: String,
        keyBytes: ByteArray,
        keyFp: String,
        qrUrl: String,
        initialTicket: String? = null,
    ) {
        val gen = sessionGen.incrementAndGet()
        reconnectJob?.cancel()
        reconnectJob = null
        activeWs?.close(1000, "switch room")
        activeWs = null
        clearRoomPeers()
        activeKey?.fill(0)

        activeKey = keyBytes
        activeKeyFp = keyFp
        activeBaseUrl = baseUrl
        activeRoomId = roomId
        activeQrUrl = qrUrl
        reconnectAttempt = 0

        _state.value = State(
            active = true,
            wsConnected = false,
            baseUrl = baseUrl,
            roomId = roomId,
            qrUrl = qrUrl,
            accountRoom = accountRoom,
            peers = emptyMap(),
            error = null,
        )
        connectWs(gen, initialTicket)
    }

    @Synchronized
    private fun connectWs(gen: Int, ticket: String?) {
        if (sessionGen.get() != gen) return
        val wsUrl = runCatching {
            ScanDropCrypto.buildWsUrl(activeBaseUrl, activeRoomId, app.settings.deviceName())
        }.getOrElse { e ->
            _state.value = _state.value.copy(wsConnected = false, error = e.message)
            return
        }
        val req = Request.Builder().url(wsUrl).build()
        val client = if (reconnectAttempt % 2 == 1) httpSystem else httpDirect
        val ws = client.newWebSocket(
            req,
            object : WebSocketListener() {
                override fun onOpen(webSocket: WebSocket, response: Response) {
                    synchronized(this@ScanDropClient) {
                        if (sessionGen.get() != gen || activeWs !== webSocket) {
                            webSocket.close(1000, "stale")
                            return
                        }
                        // Send the broker ticket first. Admission has a short deadline after open.
                        if (accountRoom) {
                            if (ticket.isNullOrBlank() || app.account.currentToken() == null) {
                                webSocket.close(1008, "account room auth unavailable")
                                return
                            }
                            webSocket.send(JSONObject().put("type", "room-auth").put("ticket", ticket).toString())
                        } else {
                            sendCryptoHello(webSocket, to = null, reply = false)
                        }
                    }
                }

                override fun onMessage(webSocket: WebSocket, text: String) {
                    if (sessionGen.get() != gen) return
                    scope.launch(rxDispatcher) { handleTextMessage(webSocket, gen, text) }
                }

                override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
                    if (sessionGen.get() != gen) return
                    scope.launch(rxDispatcher) { handleBinaryMessage(webSocket, gen, bytes.toByteArray()) }
                }

                override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                    webSocket.close(1000, null)
                }

                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                    handleDisconnect(gen, webSocket, null)
                }

                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                    handleDisconnect(gen, webSocket, t.message ?: t.javaClass.simpleName)
                }
            },
        )
        activeWs = ws
    }

    @Synchronized
    private fun handleDisconnect(gen: Int, ws: WebSocket?, errMsg: String?) {
        if (sessionGen.get() != gen || activeWs !== ws) return
        activeWs = null
        clearRoomPeers()
        _state.value = _state.value.copy(wsConnected = false, peers = emptyMap(), offers = emptyList(), error = errMsg, busyText = null)
        TransferNotification.refresh(app)

        val backoff = BACKOFF_MS[reconnectAttempt.coerceAtMost(BACKOFF_MS.lastIndex)]
        reconnectAttempt++
        reconnectJob?.cancel()
        reconnectJob = scope.launch {
            delay(backoff)
            if (sessionGen.get() != gen) return@launch
            if (!accountRoom) {
                connectWs(gen, null)
                return@launch
            }
            // Fetch fresh admission before reconnecting, outside the room lock.
            val accountScope = app.account.syncScope
            val token = app.account.currentToken()
            val auth = token?.let { Native.accountTransferRoom(it) }?.let { runCatching { JSONObject(it) }.getOrNull() }
            synchronized(this@ScanDropClient) {
                if (sessionGen.get() != gen || app.account.syncScope !== accountScope || activeWs != null) return@launch
                if (auth == null || app.account.currentToken() != token || auth.optString("id") != activeRoomId ||
                    auth.optString("key").trimEnd('=') != activeKeyB64 || auth.optString("wsTicket").isBlank()) {
                    handleDisconnect(gen, null, app.getString(R.string.qr_account_room_unavailable))
                    return@launch
                }
                accountRelayAllowed = auth.optBoolean("relayAllowed", false)
                connectWs(gen, auth.optString("wsTicket"))
            }
        }
    }

    private fun sendCryptoHello(ws: WebSocket, to: String?, reply: Boolean) {
        val msg = JSONObject()
            .put("type", "crypto-hello")
            .put("e2ee", true)
            .put("keyFp", activeKeyFp)
            .put("machineTag", machineTag())
            .put("noRtc", false)
            .put("reply", reply)
        if (!to.isNullOrBlank()) msg.put("to", to)
        ws.send(msg.toString())
    }

    private suspend fun sendChunk(ws: WebSocket, peer: String, raw: String): Boolean {
        val deadline = android.os.SystemClock.elapsedRealtime() + 12_000L
        while (android.os.SystemClock.elapsedRealtime() < deadline) {
            val waitMs = synchronized(this) {
                if (activeWs !== ws || peer !in peersMap) return false
                if (rtc.isOpen(peer)) {
                    if (rtc.bufferedAmount(peer) <= MAX_BUFFERED_BYTES) return rtc.sendText(peer, raw)
                    10L
                } else if (accountRoom && accountRelayAllowed) {
                    if (ws.queueSize() <= MAX_BUFFERED_BYTES) return ws.send(raw)
                    20L
                } else {
                    rtc.ensureConnected(peer)
                    80L
                }
            }
            delay(waitMs)
        }
        return false
    }

    // Called under the room lock. Only file control messages can always use signalling.
    private fun sendToPeer(ws: WebSocket, peer: String, msg: JSONObject): Boolean {
        if (activeWs !== ws || peer !in peersMap) return false
        val raw = msg.put("to", peer).toString()
        val kind = msg.optString("type")
        if (kind == "file-offer" || kind == "file-decline") return ws.send(raw)
        if (rtc.isOpen(peer) && rtc.sendText(peer, raw)) return true
        rtc.ensureConnected(peer)
        return ((accountRoom && accountRelayAllowed) || kind in FILE_SIGNALS) && ws.send(raw)
    }

    private fun handleTextMessage(ws: WebSocket, gen: Int, raw: String, directFrom: String? = null) {
        if (sessionGen.get() != gen || activeWs !== ws) return
        val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return
        val kind = obj.optString("type")
        if (directFrom != null) {
            if (kind !in DIRECT_DATA_TYPES) return
            obj.put("from", directFrom)
        }
        val fromId = obj.optString("from")
        synchronized(this) {
            if (activeWs !== ws || sessionGen.get() != gen) return
            if (obj.optString("to").let { it.isNotBlank() && it != selfClientId }) return
            if (kind in DIRECT_DATA_TYPES && fromId !in peersMap) return
            if (directFrom == null && (kind == "file-chunk" || kind == "text") && !(accountRoom && accountRelayAllowed)) return
            if (fromId == selfClientId || fromId in sameMachinePeers && kind != "crypto-hello") return
            when (kind) {
                "welcome", "peers", "peer-joined" -> {
                    if (kind == "welcome") {
                        reconnectAttempt = 0
                        selfClientId = obj.optStringOrNull("clientId")
                        _state.value = _state.value.copy(wsConnected = true, error = null)
                    }
                    val next = if (kind == "peer-joined") peersMap.toMutableMap() else mutableMapOf()
                    fun addPeer(p: JSONObject) {
                        val id = p.optString("clientId")
                        if (id.isBlank() || id == selfClientId || id in sameMachinePeers) return
                        next[id] = p.optString("device").ifBlank { app.getString(R.string.unknown_device) }
                    }
                    if (kind == "peer-joined") {
                        addPeer(obj)
                    } else {
                        val arr = obj.optJSONArray("peers")
                        if (arr != null) {
                            for (i in 0 until arr.length()) arr.optJSONObject(i)?.let(::addPeer)
                        }
                    }
                    updatePeers(ws, next)
                    return
                }
                "peer-left" -> {
                    val id = obj.optString("clientId")
                    sameMachinePeers.remove(id)
                    updatePeers(ws, peersMap - id)
                    return
                }
                "crypto-hello" -> {
                    val fp = obj.optString("keyFp")
                    if (!obj.optBoolean("e2ee") || (fp.isNotEmpty() && fp != activeKeyFp)) {
                        sessionGen.incrementAndGet()
                        ws.close(1000, "key mismatch")
                        activeWs = null
                        clearRoomPeers()
                        _state.value = _state.value.copy(
                            wsConnected = false, peers = emptyMap(), offers = emptyList(),
                            error = app.getString(R.string.scandrop_key_mismatch),
                        )
                        TransferNotification.refresh(app)
                        return
                    }
                    val ownTag = machineTag()
                    if (fromId.isNotBlank() && ownTag.isNotEmpty() && obj.optString("machineTag") == ownTag) {
                        sameMachinePeers.add(fromId)
                        updatePeers(ws, peersMap - fromId)
                    }
                    if (!obj.optBoolean("reply") && fromId.isNotBlank()) {
                        sendCryptoHello(ws, to = fromId, reply = true)
                    }
                    return
                }
                "rtc-offer", "rtc-answer", "rtc-ice", "rtc-bye", "rtc-reprobe" -> {
                    if (fromId in peersMap) rtc.handleSignal(obj, selfClientId.orEmpty())
                    return
                }
                "file-accept", "file-decline", "file-ack" -> {
                    val id = obj.optString("transferId")
                    val delivery = transfers.outgoing[id]?.takeIf { it.peer == fromId }
                    when (kind) {
                        "file-accept" -> delivery?.accept(obj.optBoolean("chunkAcks"))
                        "file-ack" -> delivery?.acknowledge(obj.optInt("contiguousIndex", -1))
                        "file-decline" -> {
                            delivery?.cancel()
                            if (transfers.offers[id]?.sender == fromId) {
                                transfers.offers.remove(id)
                                publishPeers()
                            }
                            if (transfers.incoming[id]?.offer?.sender == fromId) {
                                transfers.incoming.remove(id)?.discard()
                            }
                        }
                    }
                    return
                }
            }
        }
        when (kind) {
            "text" -> {
                val payload = obj.optJSONObject("payload") ?: return
                val key = activeKey ?: return
                val plain = runCatching { ScanDropCrypto.decryptPayloadJson(key, payload) }.getOrNull() ?: return
                val text = String(plain, Charsets.UTF_8)
                if (text.isBlank() || activeWs !== ws) return
                app.clipboard.write(text)
                val isUrl = TransferHistory.isPureUrl(text)
                TransferHistory.record(
                    kind = TransferHistory.Kind.TEXT,
                    outgoing = false,
                    title = app.getString(if (isUrl) R.string.transfer_hist_url else R.string.transfer_hist_text),
                    preview = text.replace('\n', ' ').take(120),
                    source = TransferHistory.Source.SCANDROP,
                    fullText = text,
                )
            }
            "file-chunk" -> {
                val frame = obj.optString("frame")
                if (frame.length > 512 * 1024) return
                val bytes = runCatching { ScanDropCrypto.decodeBase64Url(frame) }.getOrNull() ?: return
                handleBinaryMessage(ws, gen, bytes, fromId, obj.optString("transferId"))
            }
            "file-start", "file-offer" -> {
                val tid = obj.optString("transferId").takeIf { it.isNotBlank() && it.length <= 96 } ?: return
                val senderId = fromId
                val encMeta = obj.optJSONObject("meta") ?: return
                val key = activeKey ?: return
                val metaBytes = runCatching { ScanDropCrypto.decryptPayloadJson(key, encMeta) }.getOrNull() ?: return
                val meta = runCatching { JSONObject(String(metaBytes, Charsets.UTF_8)) }.getOrNull() ?: return
                val ownTag = machineTag()
                if (ownTag.isNotEmpty() && meta.optString("senderMachine") == ownTag) return
                val name = ClipFiles.sanitizeFilename(meta.optString("name", "file"))
                val size = meta.optLong("size", 0L)
                val mime = meta.optString("mime").takeIf { it.isNotBlank() && it != "application/octet-stream" }
                    ?: ClipFiles.inferMimeType(name)
                val totalChunks = meta.optInt("totalChunks", 0)
                if (size < 0 || totalChunks !in 0..MAX_TOTAL_CHUNKS || ((size == 0L) != (totalChunks == 0))) return
                synchronized(this) {
                    if (activeWs !== ws || activeKey !== key || senderId !in peersMap) return
                    val existing = transfers.incoming[tid]
                    if (existing != null) {
                        if (existing.offer.sender == senderId) sendAck(ws, senderId, tid, -1, existing.nextContiguous - 1)
                        return
                    }
                    if (tid in transfers.offers || transfers.offers.size + transfers.incoming.size >= 64) return
                    transfers.offers[tid] = FileInvitation(tid, senderId, name, size, mime, totalChunks)
                    publishPeers()
                }
            }
            "file-end" -> {
                val tid = obj.optString("transferId")
                val tr = synchronized(this) {
                    if (activeWs !== ws || transfers.incoming[tid]?.offer?.sender != fromId) return
                    transfers.incoming.remove(tid) ?: return
                }
                val offer = tr.offer
                try {
                    tr.out.flush()
                    tr.out.close()
                } catch (e: Exception) {
                    failIncoming(ws, tr, e)
                    return
                }
                if (tr.nextContiguous == offer.chunks && tr.oos.isEmpty() && tr.tempFile.length() == offer.size) {
                    val savedUri = runCatching { ClipFiles.saveStreamToDownloads(app, emptyList(), offer.name, offer.mime) { dst ->
                        tr.tempFile.inputStream().use { src -> src.copyTo(dst) }
                    } }.getOrNull()
                    tr.tempFile.delete()
                    if (savedUri != null) {
                        val isImg = offer.mime.startsWith("image/", ignoreCase = true) || ClipFiles.isImageFilename(offer.name)
                        val recordId = TransferHistory.record(
                            kind = if (isImg) TransferHistory.Kind.IMAGE else TransferHistory.Kind.FILE,
                            outgoing = false,
                            title = offer.name,
                            preview = buildList {
                                if (offer.size > 0L) add(TransferHistory.formatSize(offer.size))
                                add(app.getString(R.string.transfer_saved_in_downloads))
                            }.joinToString(" · "),
                            source = TransferHistory.Source.SCANDROP,
                            savedUri = savedUri.toString(),
                            mimeType = offer.mime,
                            sizeBytes = offer.size,
                        )
                        ClipFiles.postIncomingBanner(
                            recordId = recordId,
                            title = offer.name,
                            savedUri = savedUri.toString(),
                            mimeType = offer.mime,
                        )
                        ClipFiles.notifySavedFile(app, offer.name, savedUri, offer.mime)
                        mainHandler.post {
                            Toast.makeText(
                                app,
                                app.getString(R.string.transfer_received_saved, offer.name),
                                Toast.LENGTH_SHORT,
                            ).show()
                        }
                    } else {
                        Log.w(TAG, "ScanDrop received file could not be saved: ${offer.name}")
                        synchronized(this) {
                            if (activeWs === ws) _state.value = _state.value.copy(error = app.getString(R.string.scandrop_save_failed))
                        }
                    }
                } else {
                    Log.w(TAG, "ScanDrop incomplete file discarded: ${offer.name} (${tr.nextContiguous}/${offer.chunks})")
                    tr.tempFile.delete()
                }
            }
        }
    }

    private fun handleBinaryMessage(
        ws: WebSocket,
        gen: Int,
        bin: ByteArray,
        directFrom: String? = null,
        expectedId: String? = null,
    ) {
        val frame = runCatching { ScanDropCrypto.unpackChunkFrame(bin) }.getOrNull() ?: return
        if (expectedId != null && frame.transferId != expectedId) return
        val key = activeKey ?: return
        val tr = synchronized(this) {
            if (sessionGen.get() != gen || activeWs !== ws || activeKey !== key) return
            if (directFrom == null && !(accountRoom && accountRelayAllowed)) return
            transfers.incoming[frame.transferId] ?: return
        }
        val offer = tr.offer
        if (directFrom != null && offer.sender != directFrom) return
        if (frame.chunkIndex !in 0 until offer.chunks) return
        val plain = runCatching { ScanDropCrypto.decryptBytes(key, frame.iv, frame.cipher) }.getOrNull() ?: return
        val contiguous = try {
            synchronized(tr) {
                if (frame.chunkIndex < tr.nextContiguous || tr.oos.containsKey(frame.chunkIndex)) return
                if (plain.size > 256 * 1024 || plain.size > offer.size - tr.receivedBytes) return
                if (frame.chunkIndex != tr.nextContiguous && tr.oos.size >= MAX_OOS_CHUNKS) return
                tr.receivedBytes += plain.size
                tr.lastProgressMs = android.os.SystemClock.elapsedRealtime()
                tr.oos[frame.chunkIndex] = plain
                while (true) {
                    val next = tr.oos.remove(tr.nextContiguous) ?: break
                    tr.out.write(next)
                    tr.nextContiguous++
                }
                tr.nextContiguous - 1
            }
        } catch (e: java.io.IOException) {
            failIncoming(ws, tr, e)
            return
        }
        synchronized(this) {
            if (transfers.incoming[offer.id] === tr) sendAck(ws, offer.sender, offer.id, frame.chunkIndex, contiguous)
        }
    }

    private fun sendAck(ws: WebSocket, to: String, tid: String, receivedIdx: Int, contiguousIdx: Int) {
        val msg = JSONObject()
            .put("type", "file-ack")
            .put("transferId", tid)
            .put("receivedIndex", receivedIdx)
            .put("contiguousIndex", contiguousIdx)
        sendToPeer(ws, to, msg)
    }

    private fun rxTempDir(): File = File(app.cacheDir, "scandrop_rx").apply { mkdirs() }

    @Synchronized
    private fun failIncoming(ws: WebSocket, tr: ScanDropTransfers.IncomingFile, error: Throwable) {
        tr.discard()
        if (activeWs !== ws) return
        transfers.incoming.remove(tr.offer.id, tr)
        sendToPeer(ws, tr.offer.sender, JSONObject().put("type", "file-decline").put("transferId", tr.offer.id))
        Log.w(TAG, "ScanDrop receive failed: ${error.javaClass.simpleName}")
        _state.value = _state.value.copy(error = app.getString(R.string.scandrop_receive_failed))
    }

    companion object {
        private val DIRECT_DATA_TYPES = setOf("file-offer", "file-start", "file-accept", "file-decline", "file-ack", "file-end", "file-chunk", "text")
        private val FILE_SIGNALS = setOf("file-offer", "file-accept", "file-decline", "file-end", "file-ack")
        private const val TAG = "ScanDropClient"
        private const val CHUNK_SIZE = 32 * 1024
        private const val MAX_BUFFERED_BYTES = 1024L * 1024L
        private const val RECEIVE_TIMEOUT_MS = 90_000L
        private const val MAX_OOS_CHUNKS = 64
        private const val MAX_TOTAL_CHUNKS = 1_000_000
        private const val OFFER_TTL_MS = 5 * 60 * 1000L
        private const val OFFER_EXPIRY_SWEEP_MS = 15_000L
        private val BACKOFF_MS = longArrayOf(1000L, 2000L, 4000L, 8000L, 15000L)
    }
}
