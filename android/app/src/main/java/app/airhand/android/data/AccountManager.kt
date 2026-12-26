package app.airhand.android.data

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.AtomicFile
import app.airhand.android.BuildConfig
import app.airhand.android.R
import app.airhand.android.core.DirectNetwork
import app.airhand.android.core.Native
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONArray
import org.json.JSONObject
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.security.KeyStore
import java.security.MessageDigest
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * 受邀用户账号认证、白名单核验与跨端扫码授权 Windows 登录管理器（对接自建 `airhand-auth` 服务）。
 */
class AccountManager(
    context: Context,
    private val onAccountChanged: (String?) -> Unit = {},
    private val deviceNameProvider: () -> String = { "Android" },
) {
    data class AccountState(
        val enabled: Boolean = BuildConfig.AUTH_URL.isNotBlank(),
        val loggedIn: Boolean = BuildConfig.AUTH_URL.isBlank(),
        val offlineGrace: Boolean = false,
        val userId: String = "",
        val phone: String = "",
        val passwordSet: Boolean = false,
        val notice: String? = null,
        val savedAccounts: List<SavedAccount> = emptyList(),
    )

    data class SavedAccount(
        val userId: String,
        val phone: String,
        val active: Boolean,
    )

    data class RepoChangeSnapshot(
        val revision: String,
        val profileRevisions: Map<String, String>,
    )

    data class QrCreateResult(
        val qrId: String,
        val pollSecret: String,
        val qrPayload: String,
        val expiresIn: Int,
    )

    data class QrPollResult(
        val status: String,
        val phoneMasked: String?,
        val expiresIn: Int?,
        val account: AccountState?,
    )

    data class QrScanInfo(
        val qrId: String,
        val deviceName: String,
        val platform: String,
        val phone: String,
        val expiresIn: Int,
    )

    data class CaptchaChallenge(
        val challengeId: String,
        val width: Int,
        val height: Int,
        val pieceSize: Int,
        val y: Int,
        val bgPng: String,
        val piecePng: String,
        val expiresIn: Int,
    )

    data class LoggedInSession(
        val id: String,
        val deviceName: String,
        val platform: String,
        val ip: String,
        val createdAt: Long,
        val lastSeenAt: Long,
        val expiresAt: Long,
        val isCurrent: Boolean,
    )

    private data class StoredSession(
        val accessToken: String,
        val userId: String,
        val phone: String,
        val passwordSet: Boolean,
        val verifiedAt: Long,
        val expiresAt: Long,
    )

    private val file = File(context.filesDir, "account.json")
    private val accountsDir = File(context.filesDir, "accounts")
    private val lock = Any()
    private val verificationLock = Any()
    @Volatile private var activeSession: StoredSession? = null
    @Volatile internal var syncScope = Any()
        private set
    private val _state = MutableStateFlow(loadInitialState())
    val state: StateFlow<AccountState> = _state.asStateFlow()

    init {
        EndpointFailover.init(context)
    }

    val enabled: Boolean get() = BuildConfig.AUTH_URL.isNotBlank()
    val baseUrl: String get() = EndpointFailover.activeAuthUrl()

    private fun loadInitialState(): AccountState {
        if (!enabled) return AccountState(enabled = false, loggedIn = true)
        val sess = loadSession()?.takeIf { AccountValidation.recent(it.verifiedAt, it.expiresAt, System.currentTimeMillis()) }
            ?: return AccountState(enabled = true, loggedIn = false, savedAccounts = readSavedAccounts(null))
        activeSession = sess
        return AccountState(
            enabled = true,
            loggedIn = true,
            offlineGrace = false,
            userId = sess.userId,
            phone = sess.phone,
            passwordSet = sess.passwordSet,
            notice = null,
            savedAccounts = readSavedAccounts(sess.userId),
        )
    }

    fun isAuthenticatedLocal(): Boolean {
        if (!enabled) return true
        return _state.value.loggedIn && currentToken() != null
    }

    // Controller and device-store callbacks can hold their own locks. Do not
    // re-enter the account lock or Android Keystore from those callbacks.
    fun currentToken(): String? = activeSession?.takeIf {
        AccountValidation.recent(it.verifiedAt, it.expiresAt, System.currentTimeMillis())
    }?.accessToken

    internal fun <T> withSyncScope(scope: Any, action: () -> T): T = synchronized(lock) {
        if (enabled && (scope !== syncScope || !isAuthenticatedLocal())) error("AUTH:account_changed")
        action()
    }

    private fun changeScope(userId: String?) {
        activeSession = null
        syncScope = Any()
        if (enabled) Native.setAccountLease(null, 0L)
        onAccountChanged(userId)
    }

    private fun installLease(response: JSONObject, session: StoredSession, serverDateMs: Long? = null) {
        val lease = response.optJSONObject("pairing_lease")
        val normalized = if (lease != null && serverDateMs != null && serverDateMs > 0L) {
            val rawExpires = lease.optLong("expires_at", 0L)
            val ttl = rawExpires - serverDateMs
            if (ttl in 1L..150_000L) {
                JSONObject(lease.toString()).put("expires_at", System.currentTimeMillis() + ttl)
            } else {
                lease
            }
        } else {
            lease
        }
        Native.setAccountLease(normalized?.toString(), session.expiresAt)
    }

    fun hasSavedSession(): Boolean = loadSession() != null

    /** Save the active login locally, then open the sign-in screen so another account can be added. */
    fun prepareAccountAddition(): Boolean = synchronized(lock) {
        if (!enabled) return@synchronized false
        val current = readSessionFrom(file) ?: return@synchronized false
        if (current.userId.isBlank() || !persistSession(current, savedSessionFile(current.userId))) {
            return@synchronized false
        }
        val removed = runCatching {
            AtomicFile(file).delete()
            !file.exists()
        }.getOrDefault(false)
        if (!removed) return@synchronized false

        changeScope(null)
        _state.value = AccountState(
            enabled = true,
            loggedIn = false,
            savedAccounts = readSavedAccounts(null),
        )
        true
    }

    /** Switch to a locally saved account only after the server confirms that its token still belongs to that account. */
    fun switchSavedAccount(userId: String): Result<AccountState> = runCatching {
        if (!enabled) error("AUTH:disabled")
        val cleanUserId = userId.trim()
        if (cleanUserId.isEmpty() || cleanUserId.length > 256) error("AUTH:account_not_found")
        val targetFile = savedSessionFile(cleanUserId)
        val originalScope = syncScope
        val snapshot = synchronized(lock) {
            readSessionFrom(targetFile)?.takeIf { it.userId == cleanUserId }
                ?: readSessionFrom(file)?.takeIf { it.userId == cleanUserId }
        } ?: error("AUTH:account_not_found")

        val resp = requestJsonWithDate("GET", "/v1/me", bearer = snapshot.accessToken)
        val code = resp.code
        val response = resp.json
        val serverDateMs = resp.serverDateMs
        val confirmedUserId = if (code == 200 && resp.validJson) AccountValidation.identity(response) else null
        if (code != 200 || !resp.validJson || confirmedUserId != cleanUserId) {
            if (isExplicitAuthRejection(code, response, resp.validJson)) {
                synchronized(lock) {
                    if (readSessionFrom(targetFile)?.accessToken == snapshot.accessToken) {
                        runCatching { AtomicFile(targetFile).delete() }
                        _state.value = _state.value.copy(savedAccounts = readSavedAccounts(_state.value.userId))
                    }
                }
            }
            error(
                when {
                    code == 200 && !resp.validJson -> "AUTH:invalid_response"
                    code == 200 -> "AUTH:account_changed"
                    else -> mapApiError(code, response)
                },
            )
        }

        val now = System.currentTimeMillis()
        val verified = snapshot.copy(
            phone = (response.opt("phone") as? String)?.takeIf { it.isNotBlank() } ?: snapshot.phone,
            passwordSet = response.opt("password_set") as? Boolean ?: snapshot.passwordSet,
            verifiedAt = now,
        )
        synchronized(lock) {
            if (originalScope !== syncScope) error("AUTH:account_changed")
            val latest = readSessionFrom(targetFile)
                ?: readSessionFrom(file)?.takeIf { it.userId == cleanUserId }
                ?: error("AUTH:account_changed")
            if (latest.accessToken != snapshot.accessToken || latest.userId != snapshot.userId) {
                error("AUTH:account_changed")
            }
            saveSession(verified)
            installLease(response, verified, serverDateMs)
            _state.value
        }
    }

    /** Long-poll account-owned sync changes. The server authenticates the bearer token and scopes the watch by user ID. */
    fun watchRepoChange(revision: String?): Result<RepoChangeSnapshot> = runCatching {
        val snapshot = loadSession() ?: error("AUTH:unauthorized")
        val validRevision = AccountValidation.repoRevision(revision)
        val resp = requestJsonWithDate(
            "GET",
            "/v1/repo/changes",
            bearer = snapshot.accessToken,
            headers = validRevision?.let { mapOf("If-None-Match" to it) } ?: emptyMap(),
            readTimeoutMs = REPO_WATCH_TIMEOUT_MS,
        )
        val code = resp.code
        val response = resp.json
        if (isExplicitAuthRejection(code, response, resp.validJson)) {
            val notice = mapApiError(code, response)
            revokeIfCurrent(snapshot.accessToken, notice)
            error(notice)
        }
        if (code != 200 || !resp.validJson) error(if (code == 200) "AUTH:invalid_response" else mapApiError(code, response))
        val nextRevision = AccountValidation.repoRevision(response.optString("revision", ""))
            ?: error("AUTH:invalid_response")
        val profileObject = response.optJSONObject("profileRevisions") ?: JSONObject()
        val profileRevisions = buildMap {
            val keys = profileObject.keys()
            while (keys.hasNext()) {
                val key = keys.next()
                val value = profileObject.optString(key, "")
                if (value.matches(Regex("[a-f0-9]{64}"))) put(key, value)
            }
        }
        if (loadSession()?.accessToken != snapshot.accessToken) error("AUTH:account_changed")
        RepoChangeSnapshot(nextRevision, profileRevisions)
    }

    private fun savedSessionFile(userId: String): File {
        val digest = MessageDigest.getInstance("SHA-256").digest(userId.toByteArray(Charsets.UTF_8))
        val name = digest.joinToString("") { "%02x".format(it) }
        return File(accountsDir, "$name.json")
    }

    private fun getOrCreateKey(): SecretKey? = runCatching {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return@runCatching it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        gen.init(
            KeyGenParameterSpec.Builder(
                KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        gen.generateKey()
    }.getOrNull()

    private fun sealToken(plain: String): String? = runCatching {
        val key = getOrCreateKey() ?: return@runCatching null
        val c = Cipher.getInstance("AES/GCM/NoPadding")
        c.init(Cipher.ENCRYPT_MODE, key)
        val iv = c.iv
        val ct = c.doFinal(plain.toByteArray(Charsets.UTF_8))
        val combined = ByteArray(1 + iv.size + ct.size)
        combined[0] = iv.size.toByte()
        System.arraycopy(iv, 0, combined, 1, iv.size)
        System.arraycopy(ct, 0, combined, 1 + iv.size, ct.size)
        Base64.encodeToString(combined, Base64.NO_WRAP)
    }.getOrNull()

    private fun openToken(sealed: String): String? = runCatching {
        val key = getOrCreateKey() ?: return@runCatching null
        val combined = Base64.decode(sealed, Base64.NO_WRAP)
        if (combined.size < 14) return@runCatching null
        val ivLen = combined[0].toInt() and 0xFF
        if (ivLen != 12 || combined.size <= 1 + ivLen) return@runCatching null
        val iv = combined.copyOfRange(1, 1 + ivLen)
        val ct = combined.copyOfRange(1 + ivLen, combined.size)
        val c = Cipher.getInstance("AES/GCM/NoPadding")
        c.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv))
        String(c.doFinal(ct), Charsets.UTF_8)
    }.getOrNull()

    private fun readSessionFrom(target: File): StoredSession? {
        val raw = JsonFile.read(target) ?: return null
        val o = runCatching { JSONObject(raw) }.getOrNull() ?: return null
        val hasSealedToken = o.has("tokenSealed")
        val value = if (hasSealedToken) openToken(o.optString("tokenSealed", "")) else o.opt("accessToken")
        val token = AccountValidation.token(value) ?: return null
        val expiresAt = o.optLong("expiresAt", 0L)
        if (expiresAt <= System.currentTimeMillis()) {
            runCatching { AtomicFile(target).delete() }
            return null
        }
        val session = StoredSession(
            accessToken = token,
            userId = o.optString("userId", ""),
            phone = o.optString("phone", ""),
            passwordSet = o.optBoolean("passwordSet", false),
            verifiedAt = o.optLong("verifiedAt", 0L),
            expiresAt = expiresAt,
        )
        if (!hasSealedToken && !persistSession(session, target)) return null
        return session
    }

    private fun loadSession(): StoredSession? = synchronized(lock) {
        readSessionFrom(file)?.also { session ->
            if (session.userId.isNotBlank()) {
                val savedFile = savedSessionFile(session.userId)
                if (!savedFile.exists()) persistSession(session, savedFile)
            }
        }
    }

    private fun persistSession(s: StoredSession, target: File = file): Boolean {
        val sealed = sealToken(s.accessToken) ?: return false
        val o = JSONObject()
            .put("userId", s.userId)
            .put("phone", s.phone)
            .put("passwordSet", s.passwordSet)
            .put("verifiedAt", s.verifiedAt)
            .put("expiresAt", s.expiresAt)
        o.put("tokenSealed", sealed)
        val atomic = AtomicFile(target)
        val output = runCatching { atomic.startWrite() }.getOrNull() ?: return false
        return try {
            output.write(o.toString().toByteArray(Charsets.UTF_8))
            atomic.finishWrite(output)
            true
        } catch (_: Exception) {
            runCatching { atomic.failWrite(output) }
            false
        }
    }

    private fun saveSession(s: StoredSession) = synchronized(lock) {
        val previousUserId = readSessionFrom(file)?.userId
        if (previousUserId != null && previousUserId != s.userId) {
            val previous = readSessionFrom(file) ?: error("AUTH:storage_error")
            if (!persistSession(previous, savedSessionFile(previous.userId))) error("AUTH:storage_error")
        }
        if (s.userId.isBlank() || !persistSession(s, savedSessionFile(s.userId)) || !persistSession(s)) {
            error("AUTH:storage_error")
        }
        if (activeSession?.accessToken != s.accessToken || activeSession?.userId != s.userId) {
            changeScope(s.userId)
        }
        activeSession = s
        _state.value = AccountState(
            enabled = enabled,
            loggedIn = true,
            offlineGrace = false,
            userId = s.userId,
            phone = s.phone,
            passwordSet = s.passwordSet,
            notice = null,
            savedAccounts = readSavedAccounts(s.userId),
        )
    }

    private fun clearSessionLocked(notice: String?) {
        val previous = readSessionFrom(file)
        AtomicFile(file).delete()
        previous?.userId?.takeIf { it.isNotBlank() }?.let { runCatching { AtomicFile(savedSessionFile(it)).delete() } }
        changeScope(null)
        _state.value = AccountState(
            enabled = enabled,
            loggedIn = !enabled,
            offlineGrace = false,
            userId = "",
            phone = "",
            passwordSet = false,
            notice = notice,
            savedAccounts = readSavedAccounts(null),
        )
    }

    private fun readSavedAccounts(activeUserId: String?): List<SavedAccount> = synchronized(lock) {
        val sessions = LinkedHashMap<String, StoredSession>()
        readSessionFrom(file)?.takeIf { it.userId.isNotBlank() }?.let { sessions[it.userId] = it }
        accountsDir.listFiles()
            ?.asSequence()
            ?.filter { it.isFile && it.extension == "json" }
            ?.mapNotNull { readSessionFrom(it) }
            ?.filter { it.userId.isNotBlank() }
            ?.forEach { sessions.putIfAbsent(it.userId, it) }
        sessions.values
            .map { SavedAccount(it.userId, it.phone, it.userId == activeUserId) }
            .sortedWith(compareByDescending<SavedAccount> { it.active }.thenBy { it.phone })
    }

    fun logout() {
        val tok = synchronized(lock) {
            val token = loadSession()?.accessToken
            clearSessionLocked(null)
            token
        }
        if (!tok.isNullOrBlank() && enabled) {
            Thread {
                runCatching {
                    requestJson("POST", "/v1/auth/logout", bearer = tok, body = JSONObject())
                }
            }.apply { isDaemon = true; start() }
        }
    }

    internal fun revokeIfCurrent(token: String, notice: String) {
        synchronized(lock) {
            if (loadSession()?.accessToken != token) return
            clearSessionLocked(notice)
        }
    }

    private data class JsonResponse(
        val code: Int,
        val json: JSONObject,
        val validJson: Boolean,
        val serverDateMs: Long?,
    )

    private fun requestJson(
        method: String,
        path: String,
        bearer: String? = null,
        body: JSONObject? = null,
        headers: Map<String, String> = emptyMap(),
        readTimeoutMs: Int = REQUEST_TIMEOUT_MS,
    ): Pair<Int, JSONObject> {
        val resp = requestJsonWithDate(method, path, bearer, body, headers, readTimeoutMs)
        return resp.code to resp.json
    }

    private fun requestJsonWithDate(
        method: String,
        path: String,
        bearer: String? = null,
        body: JSONObject? = null,
        headers: Map<String, String> = emptyMap(),
        readTimeoutMs: Int = REQUEST_TIMEOUT_MS,
    ): JsonResponse {
        val bases = EndpointFailover.authUrls()
        require(bases.isNotEmpty()) { "AUTH:not_configured" }
        val payload = body?.toString()?.toByteArray(Charsets.UTF_8)

        val devName = runCatching { deviceNameProvider().trim().ifBlank { "Android" }.take(64) }
            .getOrDefault("Android")
        val devNameEncoded = runCatching { URLEncoder.encode(devName, "UTF-8").replace("+", "%20") }
            .getOrDefault("Android")

        fun readAll(stream: java.io.InputStream): String =
            BufferedReader(InputStreamReader(stream, Charsets.UTF_8)).use { reader ->
                val result = StringBuilder()
                val buffer = CharArray(4096)
                while (true) {
                    val n = reader.read(buffer)
                    if (n < 0) break
                    if (result.length + n > 1024 * 1024) throw java.io.IOException("response too large")
                    result.append(buffer, 0, n)
                }
                result.toString()
            }

        fun execute(url: URL, direct: Boolean): JsonResponse {
            val conn = if (direct) {
                DirectNetwork.openConnection(url)
            } else {
                url.openConnection() as HttpURLConnection
            }
            conn.requestMethod = method
            conn.connectTimeout = 9_000
            conn.readTimeout = readTimeoutMs
            conn.instanceFollowRedirects = false
            conn.setRequestProperty("X-Airhand-Device", devNameEncoded)
            conn.setRequestProperty("X-Airhand-Platform", "android")
            bearer?.let { conn.setRequestProperty("Authorization", "Bearer $it") }
            if (method == "GET" && path == "/v1/me" && bearer != null) {
                conn.setRequestProperty("X-Yunshu-Pairing", "1")
            }
            headers.forEach { (name, value) -> conn.setRequestProperty(name, value) }
            if (payload != null) {
                conn.doOutput = true
                conn.setRequestProperty("Content-Type", "application/json; charset=utf-8")
                conn.setFixedLengthStreamingMode(payload.size)
                conn.outputStream.use { it.write(payload) }
            }
            try {
                val code = conn.responseCode
                val serverDateMs = conn.date.takeIf { it > 0L }
                val stream = if (code in 200..299) {
                    conn.inputStream
                } else {
                    runCatching { conn.inputStream }.getOrElse { conn.errorStream }
                }
                val text = if (stream != null) {
                    if (code in 200..299) {
                        readAll(stream)
                    } else {
                        runCatching { readAll(stream) }.getOrDefault("")
                    }
                } else {
                    ""
                }
                val parsed = runCatching { JSONObject(text) }.getOrNull()
                return JsonResponse(code, parsed ?: JSONObject(), parsed != null, serverDateMs)
            } finally {
                conn.disconnect()
            }
        }

        fun shouldRetryViaSystemRoute(resp: JsonResponse): Boolean =
            (resp.code == 200 && !resp.validJson) ||
                resp.code in 300..399 ||
                (resp.code == 403 && !resp.validJson)

        fun isGatewayFailoverCode(code: Int): Boolean = code == 502 || code == 503 || code == 504

        var lastError: Exception? = null
        var lastResp: JsonResponse? = null
        for (base in bases) {
            val url = URL("$base$path")
            val attempt = try {
                val primary = execute(url, direct = true)
                if (shouldRetryViaSystemRoute(primary)) {
                    val fb = runCatching { execute(url, direct = false) }.getOrNull()
                    if (fb != null && (!shouldRetryViaSystemRoute(fb) || fb.validJson)) fb else primary
                } else {
                    primary
                }
            } catch (first: Exception) {
                try {
                    execute(url, direct = false)
                } catch (_: Exception) {
                    lastError = first
                    null
                }
            }
            if (attempt != null) {
                if (isGatewayFailoverCode(attempt.code)) {
                    lastResp = attempt
                    continue
                }
                EndpointFailover.recordHealthyAuthUrl(base)
                if (method == "GET" && path == "/v1/me" && attempt.code == 200 && attempt.validJson) {
                    EndpointFailover.updateFromMeResponse(attempt.json)
                }
                return attempt
            }
        }
        if (lastResp != null) return lastResp
        throw IllegalStateException("AUTH:network_error", lastError)
    }

    private fun parseAndStoreSession(res: JSONObject): AccountState {
        if (res.has("ok") && res.opt("ok") != true) error("AUTH:invalid_response")
        val token = AccountValidation.token(res.opt("access_token")) ?: error("AUTH:invalid_response")
        val user = res.optJSONObject("user") ?: error("AUTH:invalid_response")
        val id = AccountValidation.identity(user) ?: error("AUTH:invalid_response")
        val now = System.currentTimeMillis()
        val expiresAt = AccountValidation.expiresAt(res.opt("expires_in"), now) ?: error("AUTH:invalid_response")
        val s = StoredSession(
            accessToken = token,
            userId = id,
            phone = user.optString("phone", ""),
            passwordSet = res.optBoolean("password_set", user.optBoolean("password_set", false)),
            verifiedAt = now,
            expiresAt = expiresAt,
        )
        saveSession(s)
        return _state.value
    }

    fun captchaChallenge(purpose: String): Result<CaptchaChallenge> = runCatching {
        val (code, res) = requestJson(
            "POST",
            "/v1/auth/captcha/challenge",
            body = JSONObject().put("purpose", purpose.trim()),
        )
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        CaptchaChallenge(
            challengeId = res.optString("challenge_id", ""),
            width = res.optInt("width", 300),
            height = res.optInt("height", 140),
            pieceSize = res.optInt("piece_size", 52),
            y = res.optInt("y", 40),
            bgPng = res.optString("bg_png", ""),
            piecePng = res.optString("piece_png", ""),
            expiresIn = res.optInt("expires_in", 120),
        )
    }

    fun captchaVerify(
        challengeId: String,
        x: Int,
        durationMs: Long,
        trail: List<IntArray>,
    ): Result<String> = runCatching {
        val arr = JSONArray()
        for (pt in trail) {
            if (pt.size >= 3) {
                arr.put(JSONArray().put(pt[0]).put(pt[1]).put(pt[2]))
            }
        }
        val req = JSONObject()
            .put("challenge_id", challengeId.trim())
            .put("x", x)
            .put("duration_ms", durationMs)
            .put("trail", arr)
        val (code, res) = requestJson("POST", "/v1/auth/captcha/verify", body = req)
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        val tok = res.optString("captcha_token", "").trim()
        if (tok.isEmpty()) error("AUTH:captcha_failed")
        tok
    }

    fun sendSms(phone: String, captchaToken: String): Result<Int> = runCatching {
        val req = JSONObject()
            .put("phone", phone.trim())
            .put("captcha_token", captchaToken.trim())
        val (code, res) = requestJson("POST", "/v1/auth/sms/send", body = req)
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        res.optInt("expires_in", 300)
    }

    fun verifySms(
        phone: String,
        smsCode: String,
        password: String? = null,
        captchaToken: String,
    ): Result<AccountState> = runCatching {
        val devName = runCatching { deviceNameProvider().trim().ifBlank { "Android" }.take(64) }.getOrDefault("Android")
        val req = JSONObject()
            .put("phone", phone.trim())
            .put("code", smsCode.trim())
            .put("captcha_token", captchaToken.trim())
            .put("device_name", devName)
            .put("platform", "android")
        if (!password.isNullOrEmpty()) req.put("password", password)
        val (code, res) = requestJson("POST", "/v1/auth/sms/verify", body = req)
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        parseAndStoreSession(res)
    }

    fun loginPassword(phone: String, password: String, captchaToken: String): Result<AccountState> = runCatching {
        val devName = runCatching { deviceNameProvider().trim().ifBlank { "Android" }.take(64) }.getOrDefault("Android")
        val req = JSONObject()
            .put("phone", phone.trim())
            .put("password", password)
            .put("captcha_token", captchaToken.trim())
            .put("device_name", devName)
            .put("platform", "android")
        val (code, res) = requestJson("POST", "/v1/auth/password/login", body = req)
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        parseAndStoreSession(res)
    }

    fun resetPassword(
        phone: String,
        smsCode: String,
        password: String,
        captchaToken: String,
    ): Result<AccountState> = runCatching {
        val devName = runCatching { deviceNameProvider().trim().ifBlank { "Android" }.take(64) }.getOrDefault("Android")
        val req = JSONObject()
            .put("phone", phone.trim())
            .put("code", smsCode.trim())
            .put("password", password)
            .put("captcha_token", captchaToken.trim())
            .put("device_name", devName)
            .put("platform", "android")
        val (code, res) = requestJson("POST", "/v1/auth/password/reset", body = req)
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        parseAndStoreSession(res)
    }

    fun setPassword(newPassword: String, currentPassword: String? = null): Result<AccountState> = runCatching {
        val sess = loadSession() ?: error("AUTH:unauthorized")
        val req = JSONObject().put("password", newPassword)
        if (!currentPassword.isNullOrEmpty()) req.put("current_password", currentPassword)
        val resp = requestJsonWithDate("POST", "/v1/auth/password/set", bearer = sess.accessToken, body = req)
        val code = resp.code
        val res = resp.json
        if (isExplicitAuthRejection(code, res, resp.validJson)) {
            val errCode = res.optString("error", "")
            if (errCode != "invalid_current_password") {
                revokeIfCurrent(sess.accessToken, mapApiError(code, res))
            }
            error(mapApiError(code, res))
        }
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        synchronized(lock) {
            val current = loadSession()?.takeIf { it.accessToken == sess.accessToken } ?: error("AUTH:unauthorized")
            saveSession(current.copy(passwordSet = true, verifiedAt = System.currentTimeMillis()))
        }
        _state.value
    }

    /** 为本台 Android 设备生成登录二维码，供另一台已登录设备扫码授权 */
    fun qrCreate(deviceName: String, platform: String = "android"): Result<QrCreateResult> = runCatching {
        val cleanName = deviceName.trim().ifBlank { "Android" }.take(64)
        val cleanPlatform = platform.trim().lowercase().ifBlank { "android" }
        val (code, res) = requestJson(
            "POST",
            "/v1/auth/qr/create",
            body = JSONObject()
                .put("device_name", cleanName)
                .put("platform", cleanPlatform),
        )
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        QrCreateResult(
            qrId = res.optString("qr_id", ""),
            pollSecret = res.optString("poll_secret", ""),
            qrPayload = res.optString("qr_payload", ""),
            expiresIn = res.optInt("expires_in", 180),
        )
    }

    /** 轮询本台 Android 登录二维码的扫码/授权状态；对方确认后自动保存本地会话 */
    fun qrPoll(qrId: String, pollSecret: String): Result<QrPollResult> = runCatching {
        val idEnc = URLEncoder.encode(qrId.trim(), "UTF-8")
        val secEnc = URLEncoder.encode(pollSecret.trim(), "UTF-8")
        val (code, res) = requestJson("GET", "/v1/auth/qr/poll?id=$idEnc&secret=$secEnc")
        if (code != 200) error(mapApiError(code, res))
        val st = res.optString("status", "expired")
        val phoneMasked = res.optString("phone_masked", "").ifBlank { null }
        val expiresIn = if (res.has("expires_in")) res.optInt("expires_in") else null
        val account = if (st == "approved") parseAndStoreSession(res) else null
        QrPollResult(
            status = st,
            phoneMasked = phoneMasked,
            expiresIn = expiresIn,
            account = account,
        )
    }

    /** 已登录设备扫描另一台设备的登录二维码后先标记已扫码并拉取设备信息用于展示确认弹窗 */
    fun qrScan(qrId: String): Result<QrScanInfo> = runCatching {
        val sess = loadSession() ?: error("AUTH:unauthorized")
        val resp = requestJsonWithDate(
            "POST",
            "/v1/auth/qr/scan",
            bearer = sess.accessToken,
            body = JSONObject().put("qr_id", qrId.trim()),
        )
        val code = resp.code
        val res = resp.json
        if (isExplicitAuthRejection(code, res, resp.validJson)) {
            val tag = mapApiError(code, res)
            revokeIfCurrent(sess.accessToken, tag)
            error(tag)
        }
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        QrScanInfo(
            qrId = res.optString("qr_id", qrId.trim()),
            deviceName = res.optString("device_name", "Windows PC"),
            platform = res.optString("platform", "windows"),
            phone = res.optString("phone", sess.phone),
            expiresIn = res.optInt("expires_in", 180),
        )
    }

    /** Android 用户点击「确认登录电脑」或「取消」 */
    fun qrConfirm(qrId: String, approve: Boolean): Result<String> = runCatching {
        val sess = loadSession() ?: error("AUTH:unauthorized")
        val resp = requestJsonWithDate(
            "POST",
            "/v1/auth/qr/confirm",
            bearer = sess.accessToken,
            body = JSONObject()
                .put("qr_id", qrId.trim())
                .put("action", if (approve) "approve" else "reject"),
        )
        val code = resp.code
        val res = resp.json
        if (isExplicitAuthRejection(code, res, resp.validJson)) {
            val tag = mapApiError(code, res)
            revokeIfCurrent(sess.accessToken, tag)
            error(tag)
        }
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        res.optString("status", if (approve) "approved" else "rejected")
    }

    /** 未登录时预先校验扫描到的 Windows 二维码是否仍有效（仅用于登录后自动弹出确认） */
    fun qrInfo(qrId: String): Result<Pair<String, String>> = runCatching {
        val enc = URLEncoder.encode(qrId.trim(), "UTF-8")
        val (code, res) = requestJson("GET", "/v1/auth/qr/info?id=$enc")
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        res.optString("device_name", "Windows PC") to res.optString("platform", "windows")
    }

    private fun parseSessionList(res: JSONObject): List<LoggedInSession> {
        val arr = res.optJSONArray("sessions") ?: return emptyList()
        val out = ArrayList<LoggedInSession>(arr.length())
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            val id = o.optString("id", "").trim()
            if (id.isEmpty()) continue
            out.add(
                LoggedInSession(
                    id = id,
                    deviceName = o.optString("device_name", "AirHand").ifBlank { "AirHand" },
                    platform = o.optString("platform", "unknown").ifBlank { "unknown" },
                    ip = o.optString("ip", ""),
                    createdAt = o.optLong("created_at", 0L),
                    lastSeenAt = o.optLong("last_seen_at", 0L),
                    expiresAt = o.optLong("expires_at", 0L),
                    isCurrent = o.optBoolean("is_current", false),
                ),
            )
        }
        return out
    }

    /** 拉取当前账号在所有终端（Windows / Android 等）的已登录会话列表 */
    fun listSessions(): Result<List<LoggedInSession>> = runCatching {
        val sess = loadSession() ?: error("AUTH:unauthorized")
        val resp = requestJsonWithDate("GET", "/v1/auth/sessions", bearer = sess.accessToken)
        val code = resp.code
        val res = resp.json
        if (isExplicitAuthRejection(code, res, resp.validJson)) {
            val tag = mapApiError(code, res)
            revokeIfCurrent(sess.accessToken, tag)
            error(tag)
        }
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        parseSessionList(res)
    }

    /** 将指定会话（其他已登录设备）强制踢下线 */
    fun revokeSession(sessionId: String): Result<List<LoggedInSession>> = runCatching {
        val sess = loadSession() ?: error("AUTH:unauthorized")
        val resp = requestJsonWithDate(
            "POST",
            "/v1/auth/sessions/revoke",
            bearer = sess.accessToken,
            body = JSONObject().put("session_id", sessionId.trim()),
        )
        val code = resp.code
        val res = resp.json
        if (isExplicitAuthRejection(code, res, resp.validJson)) {
            val tag = mapApiError(code, res)
            revokeIfCurrent(sess.accessToken, tag)
            error(tag)
        }
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        parseSessionList(res)
    }

    /** 将除当前设备外的全部其他已登录设备强制踢下线 */
    fun revokeOtherSessions(): Result<List<LoggedInSession>> = runCatching {
        val sess = loadSession() ?: error("AUTH:unauthorized")
        val resp = requestJsonWithDate(
            "POST",
            "/v1/auth/sessions/revoke",
            bearer = sess.accessToken,
            body = JSONObject().put("all_others", true),
        )
        val code = resp.code
        val res = resp.json
        if (isExplicitAuthRejection(code, res, resp.validJson)) {
            val tag = mapApiError(code, res)
            revokeIfCurrent(sess.accessToken, tag)
            error(tag)
        }
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        parseSessionList(res)
    }

    /** 启动或切回前台时在线校验白名单与令牌 */
    fun verifySession(): AccountState = synchronized(verificationLock) {
        if (!enabled) return AccountState(enabled = false, loggedIn = true)
        val snapshot = loadSession() ?: activeSession?.takeIf {
            file.exists() && AccountValidation.recent(it.verifiedAt, it.expiresAt, System.currentTimeMillis())
        }
        val response = snapshot?.let {
            runCatching { requestJsonWithDate("GET", "/v1/me", bearer = it.accessToken) }.getOrNull()
        }
        val result = synchronized(lock) {
            val now = System.currentTimeMillis()
            val diskSession = loadSession()
            val current = diskSession ?: activeSession?.takeIf {
                file.exists() && AccountValidation.recent(it.verifiedAt, it.expiresAt, now)
            }
            if (current == null) {
                if (_state.value.loggedIn) {
                    clearSessionLocked("AUTH:unauthorized")
                }
            } else if (current.accessToken == snapshot?.accessToken) {
                val code = response?.code
                val body = response?.json ?: JSONObject()
                val validJson = response?.validJson == true
                val serverDateMs = response?.serverDateMs
                val id = if (code == 200 && validJson) AccountValidation.identity(body, current.userId) else null
                val recentGrace = AccountValidation.recent(current.verifiedAt, current.expiresAt, now)
                if (code == 200 && validJson && id != null) {
                    val updated = current.copy(
                        userId = id,
                        phone = (body.opt("phone") as? String)?.takeIf { it.isNotBlank() } ?: current.phone,
                        passwordSet = body.opt("password_set") as? Boolean ?: current.passwordSet,
                        verifiedAt = now,
                    )
                    val savedOk = runCatching {
                        saveSession(updated)
                        installLease(body, updated, serverDateMs)
                    }.isSuccess
                    if (!savedOk) {
                        // AndroidKeyStore 在息屏/后台锁定时偶发瞬时不可用：服务端已明确确认 200 合法，
                        // 仅保留内存态会话与租约，避免误清本地文件把用户踢出登录。
                        if (recentGrace) {
                            activeSession = updated
                            runCatching { installLease(body, updated, serverDateMs) }
                            _state.value = _state.value.copy(
                                loggedIn = true,
                                offlineGrace = false,
                                userId = updated.userId,
                                phone = updated.phone,
                                passwordSet = updated.passwordSet,
                                notice = null,
                            )
                        } else {
                            clearSessionLocked("AUTH:storage_error")
                        }
                    }
                } else {
                    val (decision, failureNotice) = classifyVerifyFailure(
                        code = code,
                        body = body,
                        validJson = validJson,
                        expectedUserId = current.userId,
                        recentGrace = recentGrace,
                    )
                    when (decision) {
                        VerifyDecision.OFFLINE_GRACE -> {
                            _state.value = _state.value.copy(offlineGrace = true)
                        }
                        VerifyDecision.REVOKE -> {
                            clearSessionLocked(failureNotice ?: "AUTH:unauthorized")
                        }
                        VerifyDecision.VALID -> Unit
                    }
                }
            }
            _state.value
        }
        result
    }

    internal enum class VerifyDecision { VALID, OFFLINE_GRACE, REVOKE }

    companion object {
        private const val REQUEST_TIMEOUT_MS = 9_000
        private const val REPO_WATCH_TIMEOUT_MS = 35_000

        private const val KEY_ALIAS = "airhand_account_token_v1"

        private val EXPLICIT_AUTH_ERRORS = setOf(
            "not_allowed",
            "user_disabled",
            "session_revoked",
            "unauthorized",
        )

        /** 仅当服务端明确返回 401，或返回合法 JSON 的 403 时才视作真实鉴权拒绝，防止运营商/WAF/认证门户 HTML 403 误踢下线 */
        internal fun isExplicitAuthRejection(code: Int, body: JSONObject, validJson: Boolean): Boolean =
            code == 401 || (code == 403 && validJson)

        /**
         * 对 `/v1/me` 非正常通过响应做严格分类：
         * - 真实鉴权拒绝（401、JSON 403、`disabled=true`、账号身份错配、`ok=false` 鉴权错误）立即吊销登出；
         * - 瞬时网络/断流/非 JSON 200/3xx 门户跳转/非 JSON 403/5xx 在离线宽限期内仅切 `OFFLINE_GRACE`（且不延长 `verifiedAt`）。
         */
        internal fun classifyVerifyFailure(
            code: Int?,
            body: JSONObject,
            validJson: Boolean,
            expectedUserId: String,
            recentGrace: Boolean,
        ): Pair<VerifyDecision, String?> {
            if (code == 200 && validJson) {
                if (body.opt("disabled") == true) {
                    return VerifyDecision.REVOKE to "AUTH:user_disabled"
                }
                if (body.opt("ok") == false) {
                    val err = body.optString("error", "")
                    if (err in EXPLICIT_AUTH_ERRORS) {
                        return VerifyDecision.REVOKE to mapApiError(code, body)
                    }
                    return if (recentGrace) {
                        VerifyDecision.OFFLINE_GRACE to null
                    } else {
                        VerifyDecision.REVOKE to "AUTH:invalid_response"
                    }
                }
                val rawId = body.opt("id") as? String
                if (!rawId.isNullOrBlank() && expectedUserId.isNotEmpty() && rawId != expectedUserId) {
                    return VerifyDecision.REVOKE to "AUTH:account_changed"
                }
                return if (recentGrace) {
                    VerifyDecision.OFFLINE_GRACE to null
                } else {
                    VerifyDecision.REVOKE to "AUTH:invalid_response"
                }
            }
            if (code != null && isExplicitAuthRejection(code, body, validJson)) {
                return VerifyDecision.REVOKE to mapApiError(code, body)
            }
            if (recentGrace) {
                return VerifyDecision.OFFLINE_GRACE to null
            }
            val notice = when {
                code == null || code in 300..399 || code == 408 || code == 429 || code in 500..599 -> "AUTH:network_error"
                code == 200 -> "AUTH:invalid_response"
                else -> mapApiError(code, body)
            }
            return VerifyDecision.REVOKE to notice
        }

        fun validatePassword(pw: String): Boolean {
            if (pw.length < 8 || pw.length > 20) return false
            val hasUpper = pw.any { it in 'A'..'Z' }
            val hasLower = pw.any { it in 'a'..'z' }
            val hasDigit = pw.any { it in '0'..'9' }
            val hasSpecial = pw.any { !it.isLetterOrDigit() }
            return hasUpper && hasLower && hasDigit && hasSpecial
        }

        fun maskPhone(phone: String): String {
            val s = phone.trim()
            if (s.matches(Regex("""^\+861\d{10}$"""))) {
                return "+86 ${s.substring(3, 6)}****${s.substring(10)}"
            }
            return s
        }

        fun mapApiError(status: Int, obj: JSONObject): String {
            val code = obj.optString("error", "")
            val detail = obj.optString("detail", "")
            val retry = obj.optInt("retry_after", 60)
            return when (code) {
                "not_allowed" -> "AUTH:not_allowed"
                "user_disabled" -> "AUTH:user_disabled"
                "session_revoked" -> "AUTH:session_revoked"
                "unauthorized" -> "AUTH:unauthorized"
                "invalid_phone" -> "AUTH:invalid_phone"
                "invalid_credentials" -> "AUTH:invalid_credentials"
                "invalid_current_password" -> "AUTH:invalid_current_password"
                "otp_expired" -> "AUTH:otp_expired"
                "otp_invalid" -> "AUTH:otp_invalid"
                "too_many_attempts" -> "AUTH:too_many_attempts"
                "cooldown" -> "AUTH:cooldown:$retry"
                "password_length" -> "AUTH:password_length"
                "password_complexity" -> "AUTH:password_complexity:$detail"
                "sms_unavailable", "sms_not_configured", "sms_verify_unavailable" -> "AUTH:sms_unavailable"
                "qr_expired", "qr_not_found" -> "AUTH:qr_expired"
                "qr_already_used" -> "AUTH:qr_already_used"
                "captcha_required" -> "AUTH:captcha_required"
                "captcha_invalid", "captcha_expired" -> "AUTH:captcha_expired"
                "captcha_failed" -> "AUTH:captcha_failed"
                "rate_limited" -> "AUTH:rate_limited"
                "" -> "AUTH:http_$status"
                else -> "AUTH:http_$status"
            }
        }

        fun formatError(ctx: Context, raw: String?): String {
            val msg = raw.orEmpty()
            val idx = msg.indexOf("AUTH:")
            val tag = if (idx >= 0) msg.substring(idx + 5).trim() else msg.trim()
            if (tag.startsWith("cooldown:")) {
                val sec = tag.substringAfter("cooldown:").toIntOrNull() ?: 60
                return ctx.getString(R.string.auth_err_cooldown, sec)
            }
            if (tag.startsWith("password_complexity")) {
                return ctx.getString(R.string.auth_err_password_rule)
            }
            return when (tag) {
                "not_allowed" -> ctx.getString(R.string.auth_err_not_allowed)
                "user_disabled" -> ctx.getString(R.string.auth_err_user_disabled)
                "session_revoked" -> ctx.getString(R.string.auth_err_session_revoked)
                "unauthorized" -> ctx.getString(R.string.auth_err_unauthorized)
                "invalid_phone" -> ctx.getString(R.string.auth_err_invalid_phone)
                "invalid_credentials" -> ctx.getString(R.string.auth_err_invalid_credentials)
                "invalid_current_password" -> ctx.getString(R.string.auth_err_invalid_current_password)
                "otp_expired" -> ctx.getString(R.string.auth_err_otp_expired)
                "otp_invalid" -> ctx.getString(R.string.auth_err_otp_invalid)
                "too_many_attempts" -> ctx.getString(R.string.auth_err_too_many_attempts)
                "password_length" -> ctx.getString(R.string.auth_err_password_rule)
                "sms_unavailable" -> ctx.getString(R.string.auth_err_sms_unavailable)
                "qr_expired", "qr_already_used" -> ctx.getString(R.string.auth_err_qr_expired)
                "captcha_required" -> ctx.getString(R.string.auth_err_captcha_required)
                "captcha_failed" -> ctx.getString(R.string.auth_err_captcha_failed)
                "captcha_expired" -> ctx.getString(R.string.auth_err_captcha_expired)
                "rate_limited" -> ctx.getString(R.string.auth_err_rate_limited)
                "network_error" -> ctx.getString(R.string.auth_err_network)
                "invalid_response" -> ctx.getString(R.string.auth_err_invalid_response)
                "account_changed" -> ctx.getString(R.string.auth_err_account_changed)
                "account_not_found" -> ctx.getString(R.string.auth_err_account_not_found)
                "storage_error" -> ctx.getString(R.string.auth_err_storage)
                "session_expired" -> ctx.getString(R.string.auth_err_unauthorized)
                else -> when {
                    tag.startsWith("http_") -> ctx.getString(R.string.auth_err_network)
                    msg.isNotBlank() -> msg
                    else -> ctx.getString(R.string.auth_err_generic)
                }
            }
        }
    }
}
