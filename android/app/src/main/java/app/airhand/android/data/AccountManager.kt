package app.airhand.android.data

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import app.airhand.android.BuildConfig
import app.airhand.android.R
import app.airhand.android.core.DirectNetwork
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
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * 受邀用户账号认证、白名单核验与跨端扫码授权 Windows 登录管理器（对接自建 `airhand-auth` 服务）。
 */
class AccountManager(
    context: Context,
    private val onAuthRevoked: () -> Unit = {},
    private val deviceNameProvider: () -> String = { "Android" },
    private val onServerConfig: (server: String, serverFp: String, scandropUrl: String) -> Unit = { _, _, _ -> },
) {
    data class AccountState(
        val enabled: Boolean = BuildConfig.AUTH_URL.isNotBlank(),
        val loggedIn: Boolean = BuildConfig.AUTH_URL.isBlank(),
        val offlineGrace: Boolean = false,
        val userId: String = "",
        val phone: String = "",
        val passwordSet: Boolean = false,
        val notice: String? = null,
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
    private val lock = Any()
    private val _state = MutableStateFlow(loadInitialState())
    val state: StateFlow<AccountState> = _state.asStateFlow()

    val enabled: Boolean get() = BuildConfig.AUTH_URL.isNotBlank()
    val baseUrl: String get() = BuildConfig.AUTH_URL.trimEnd('/')

    private fun loadInitialState(): AccountState {
        if (!enabled) return AccountState(enabled = false, loggedIn = true)
        val sess = loadSession() ?: return AccountState(enabled = true, loggedIn = false)
        return AccountState(
            enabled = true,
            loggedIn = true,
            offlineGrace = false,
            userId = sess.userId,
            phone = sess.phone,
            passwordSet = sess.passwordSet,
            notice = null,
        )
    }

    fun isAuthenticatedLocal(): Boolean {
        if (!enabled) return true
        return loadSession() != null
    }

    fun currentToken(): String? = loadSession()?.accessToken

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

    private fun loadSession(): StoredSession? = synchronized(lock) {
        val raw = JsonFile.read(file) ?: return null
        val o = runCatching { JSONObject(raw) }.getOrNull() ?: return null
        val sealed = o.optString("tokenSealed", "")
        val token = (if (sealed.isNotEmpty()) openToken(sealed) else null)
            ?: o.optString("accessToken", "")
        if (token.isBlank()) return null
        val expiresAt = o.optLong("expiresAt", 0L)
        if (expiresAt > 0L && expiresAt <= System.currentTimeMillis()) return null
        StoredSession(
            accessToken = token,
            userId = o.optString("userId", ""),
            phone = o.optString("phone", ""),
            passwordSet = o.optBoolean("passwordSet", false),
            verifiedAt = o.optLong("verifiedAt", 0L),
            expiresAt = expiresAt,
        )
    }

    private fun saveSession(s: StoredSession) = synchronized(lock) {
        val sealed = sealToken(s.accessToken)
        val o = JSONObject()
            .put("userId", s.userId)
            .put("phone", s.phone)
            .put("passwordSet", s.passwordSet)
            .put("verifiedAt", s.verifiedAt)
            .put("expiresAt", s.expiresAt)
        if (sealed != null) {
            o.put("tokenSealed", sealed)
        } else {
            o.put("accessToken", s.accessToken)
        }
        JsonFile.write(file, o.toString())
        _state.value = AccountState(
            enabled = enabled,
            loggedIn = true,
            offlineGrace = false,
            userId = s.userId,
            phone = s.phone,
            passwordSet = s.passwordSet,
            notice = null,
        )
    }

    private fun clearSessionLocked(notice: String?) {
        runCatching { if (file.exists()) file.delete() }
        _state.value = AccountState(
            enabled = enabled,
            loggedIn = !enabled,
            offlineGrace = false,
            userId = "",
            phone = "",
            passwordSet = false,
            notice = notice,
        )
    }

    fun logout() {
        val tok = currentToken()
        if (!tok.isNullOrBlank() && enabled) {
            Thread {
                runCatching {
                    requestJson("POST", "/v1/auth/logout", bearer = tok, body = JSONObject())
                }
            }.apply { isDaemon = true; start() }
        }
        synchronized(lock) { clearSessionLocked(null) }
        onAuthRevoked()
    }

    fun revokeFromApiError(httpCode: Int, body: String) {
        if (!enabled) return
        val o = runCatching { JSONObject(body) }.getOrNull() ?: JSONObject()
        val tag = mapApiError(httpCode, o)
        synchronized(lock) { clearSessionLocked(tag) }
        onAuthRevoked()
    }

    private fun requestJson(
        method: String,
        path: String,
        bearer: String? = null,
        body: JSONObject? = null,
    ): Pair<Int, JSONObject> {
        require(baseUrl.isNotEmpty()) { "AUTH:not_configured" }
        val url = URL("$baseUrl$path")
        val payload = body?.toString()?.toByteArray(Charsets.UTF_8)

        val devName = runCatching { deviceNameProvider().trim().ifBlank { "Android" }.take(64) }
            .getOrDefault("Android")
        val devNameEncoded = runCatching { URLEncoder.encode(devName, "UTF-8").replace("+", "%20") }
            .getOrDefault("Android")

        fun execute(direct: Boolean): Pair<Int, String> {
            val conn = if (direct) {
                DirectNetwork.openConnection(url)
            } else {
                url.openConnection() as HttpURLConnection
            }
            conn.requestMethod = method
            conn.connectTimeout = 9_000
            conn.readTimeout = 9_000
            conn.instanceFollowRedirects = true
            conn.setRequestProperty("X-Airhand-Device", devNameEncoded)
            conn.setRequestProperty("X-Airhand-Platform", "android")
            bearer?.let { conn.setRequestProperty("Authorization", "Bearer $it") }
            if (payload != null) {
                conn.doOutput = true
                conn.setRequestProperty("Content-Type", "application/json; charset=utf-8")
                conn.setFixedLengthStreamingMode(payload.size)
                conn.outputStream.use { it.write(payload) }
            }
            try {
                val code = conn.responseCode
                val stream = runCatching { conn.inputStream }.getOrElse { conn.errorStream }
                val text = if (stream != null) {
                    BufferedReader(InputStreamReader(stream, Charsets.UTF_8)).use { it.readText() }
                } else ""
                return code to text
            } finally {
                conn.disconnect()
            }
        }

        val (code, text) = try {
            execute(direct = true)
        } catch (first: Exception) {
            try {
                execute(direct = false)
            } catch (_: Exception) {
                throw IllegalStateException("AUTH:network_error", first)
            }
        }
        val json = runCatching { JSONObject(text) }.getOrElse { JSONObject().put("raw", text) }
        return code to json
    }

    private fun applyServerConfig(res: JSONObject) {
        val cfg = res.optJSONObject("server_config") ?: return
        val server = cfg.optString("server", "").trim()
        val serverFp = cfg.optString("server_fp", "").trim()
        val scandropUrl = cfg.optString("scandrop_url", "").trim()
        if (server.isNotEmpty() || scandropUrl.isNotEmpty()) {
            runCatching { onServerConfig(server, serverFp, scandropUrl) }
        }
    }

    private fun parseAndStoreSession(res: JSONObject): AccountState {
        val token = res.optString("access_token", "").trim()
        if (token.isEmpty()) error("AUTH:invalid_response")
        val user = res.optJSONObject("user") ?: JSONObject()
        val expiresInSec = res.optLong("expires_in", 30L * 24 * 3600)
        val now = System.currentTimeMillis()
        val s = StoredSession(
            accessToken = token,
            userId = user.optString("id", ""),
            phone = user.optString("email", "").ifBlank { user.optString("phone", "") },
            passwordSet = res.optBoolean("password_set", user.optBoolean("password_set", false)),
            verifiedAt = now,
            expiresAt = now + expiresInSec * 1000L,
        )
        saveSession(s)
        applyServerConfig(res)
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
            .put("email", phone.trim())
            .put("phone", phone.trim())
            .put("captcha_token", captchaToken.trim())
        val (code, res) = requestJson("POST", "/v1/auth/email/send", body = req)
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
            .put("email", phone.trim())
            .put("phone", phone.trim())
            .put("code", smsCode.trim())
            .put("captcha_token", captchaToken.trim())
            .put("device_name", devName)
            .put("platform", "android")
        if (!password.isNullOrEmpty()) req.put("password", password)
        val (code, res) = requestJson("POST", "/v1/auth/email/verify", body = req)
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        parseAndStoreSession(res)
    }

    fun loginPassword(phone: String, password: String, captchaToken: String): Result<AccountState> = runCatching {
        val devName = runCatching { deviceNameProvider().trim().ifBlank { "Android" }.take(64) }.getOrDefault("Android")
        val req = JSONObject()
            .put("email", phone.trim())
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
            .put("email", phone.trim())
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
        val (code, res) = requestJson("POST", "/v1/auth/password/set", bearer = sess.accessToken, body = req)
        if (code == 401 || code == 403) {
            val errCode = res.optString("error", "")
            if (errCode != "invalid_current_password") {
                synchronized(lock) { clearSessionLocked(mapApiError(code, res)) }
                onAuthRevoked()
            }
            error(mapApiError(code, res))
        }
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        saveSession(sess.copy(passwordSet = true, verifiedAt = System.currentTimeMillis()))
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
        val phoneMasked = res.optString("email_masked", "").ifBlank { res.optString("phone_masked", "") }.ifBlank { null }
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
        val (code, res) = requestJson(
            "POST",
            "/v1/auth/qr/scan",
            bearer = sess.accessToken,
            body = JSONObject().put("qr_id", qrId.trim()),
        )
        if (code == 401 || code == 403) {
            val tag = mapApiError(code, res)
            synchronized(lock) { clearSessionLocked(tag) }
            onAuthRevoked()
            error(tag)
        }
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        QrScanInfo(
            qrId = res.optString("qr_id", qrId.trim()),
            deviceName = res.optString("device_name", "Windows PC"),
            platform = res.optString("platform", "windows"),
            phone = res.optString("email", "").ifBlank { res.optString("phone", sess.phone) },
            expiresIn = res.optInt("expires_in", 180),
        )
    }

    /** Android 用户点击「确认登录电脑」或「取消」 */
    fun qrConfirm(qrId: String, approve: Boolean): Result<String> = runCatching {
        val sess = loadSession() ?: error("AUTH:unauthorized")
        val (code, res) = requestJson(
            "POST",
            "/v1/auth/qr/confirm",
            bearer = sess.accessToken,
            body = JSONObject()
                .put("qr_id", qrId.trim())
                .put("action", if (approve) "approve" else "reject"),
        )
        if (code == 401 || code == 403) {
            val tag = mapApiError(code, res)
            synchronized(lock) { clearSessionLocked(tag) }
            onAuthRevoked()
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
        val (code, res) = requestJson("GET", "/v1/auth/sessions", bearer = sess.accessToken)
        if (code == 401 || code == 403) {
            val tag = mapApiError(code, res)
            synchronized(lock) { clearSessionLocked(tag) }
            onAuthRevoked()
            error(tag)
        }
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        parseSessionList(res)
    }

    /** 将指定会话（其他已登录设备）强制踢下线 */
    fun revokeSession(sessionId: String): Result<List<LoggedInSession>> = runCatching {
        val sess = loadSession() ?: error("AUTH:unauthorized")
        val (code, res) = requestJson(
            "POST",
            "/v1/auth/sessions/revoke",
            bearer = sess.accessToken,
            body = JSONObject().put("session_id", sessionId.trim()),
        )
        if (code == 401 || code == 403) {
            val tag = mapApiError(code, res)
            synchronized(lock) { clearSessionLocked(tag) }
            onAuthRevoked()
            error(tag)
        }
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        parseSessionList(res)
    }

    /** 将除当前设备外的全部其他已登录设备强制踢下线 */
    fun revokeOtherSessions(): Result<List<LoggedInSession>> = runCatching {
        val sess = loadSession() ?: error("AUTH:unauthorized")
        val (code, res) = requestJson(
            "POST",
            "/v1/auth/sessions/revoke",
            bearer = sess.accessToken,
            body = JSONObject().put("all_others", true),
        )
        if (code == 401 || code == 403) {
            val tag = mapApiError(code, res)
            synchronized(lock) { clearSessionLocked(tag) }
            onAuthRevoked()
            error(tag)
        }
        if (code != 200 || !res.optBoolean("ok", false)) error(mapApiError(code, res))
        parseSessionList(res)
    }

    /** 启动或切回前台时在线校验白名单与令牌 */
    fun verifySession(): AccountState {
        if (!enabled) return AccountState(enabled = false, loggedIn = true)
        val sess = loadSession() ?: run {
            val cur = _state.value
            val next = AccountState(enabled = true, loggedIn = false, notice = cur.notice)
            _state.value = next
            return next
        }
        return try {
            val (code, res) = requestJson("GET", "/v1/me", bearer = sess.accessToken)
            when (code) {
                200 -> {
                    val updated = sess.copy(
                        userId = res.optString("id", sess.userId).ifBlank { sess.userId },
                        phone = res.optString("email", "").ifBlank { res.optString("phone", sess.phone) }.ifBlank { sess.phone },
                        passwordSet = res.optBoolean("password_set", sess.passwordSet),
                        verifiedAt = System.currentTimeMillis(),
                    )
                    saveSession(updated)
                    applyServerConfig(res)
                    _state.value
                }
                401, 403 -> {
                    val tag = mapApiError(code, res)
                    synchronized(lock) { clearSessionLocked(tag) }
                    onAuthRevoked()
                    _state.value
                }
                else -> offlineFallback(sess)
            }
        } catch (e: Exception) {
            Log.w(TAG, "verifySession offline fallback: ${e.message}")
            offlineFallback(sess)
        }
    }

    private fun offlineFallback(sess: StoredSession): AccountState {
        val now = System.currentTimeMillis()
        return if (sess.verifiedAt > 0L && (now - sess.verifiedAt) <= OFFLINE_GRACE_MS) {
            AccountState(
                enabled = true,
                loggedIn = true,
                offlineGrace = true,
                userId = sess.userId,
                phone = sess.phone,
                passwordSet = sess.passwordSet,
                notice = null,
            ).also { _state.value = it }
        } else {
            synchronized(lock) { clearSessionLocked("AUTH:network_error") }
            onAuthRevoked()
            _state.value
        }
    }

    companion object {
        private const val TAG = "airhand"
        private const val KEY_ALIAS = "airhand_account_token_v1"
        private const val OFFLINE_GRACE_MS = 7L * 24 * 60 * 60 * 1000

        fun validatePassword(pw: String): Boolean {
            if (pw.length < 8 || pw.length > 20) return false
            val hasUpper = pw.any { it in 'A'..'Z' }
            val hasLower = pw.any { it in 'a'..'z' }
            val hasDigit = pw.any { it in '0'..'9' }
            val hasSpecial = pw.any { !it.isLetterOrDigit() }
            return hasUpper && hasLower && hasDigit && hasSpecial
        }

        fun isValidEmail(email: String): Boolean {
            val s = email.trim()
            if (s.length < 5 || s.length > 254) return false
            return Regex("""^[^\s@]+@[^\s@]+\.[^\s@]+$""").matches(s)
        }

        fun maskPhone(phone: String): String {
            val s = phone.trim()
            val at = s.indexOf('@')
            if (at > 0 && at < s.length - 1) {
                val local = s.substring(0, at)
                val domain = s.substring(at + 1)
                return if (local.length <= 2) {
                    "${local.take(1)}***@$domain"
                } else {
                    "${local.take(2)}***${local.takeLast(1)}@$domain"
                }
            }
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
                "invalid_phone", "invalid_email" -> "AUTH:invalid_phone"
                "invalid_credentials" -> "AUTH:invalid_credentials"
                "invalid_current_password" -> "AUTH:invalid_current_password"
                "otp_expired" -> "AUTH:otp_expired"
                "otp_invalid" -> "AUTH:otp_invalid"
                "too_many_attempts" -> "AUTH:too_many_attempts"
                "cooldown" -> "AUTH:cooldown:$retry"
                "password_length" -> "AUTH:password_length"
                "password_complexity" -> "AUTH:password_complexity:$detail"
                "sms_unavailable", "sms_not_configured", "sms_verify_unavailable", "email_unavailable", "email_not_configured" -> "AUTH:sms_unavailable"
                "qr_expired", "qr_not_found" -> "AUTH:qr_expired"
                "qr_already_used" -> "AUTH:qr_already_used"
                "captcha_required" -> "AUTH:captcha_required"
                "captcha_invalid", "captcha_expired" -> "AUTH:captcha_expired"
                "captcha_failed" -> "AUTH:captcha_failed"
                "rate_limited" -> "AUTH:rate_limited"
                "" -> "AUTH:http_$status"
                else -> "AUTH:$code"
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
                else -> msg.ifBlank { ctx.getString(R.string.auth_err_generic) }
            }
        }
    }
}
