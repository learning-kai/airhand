package app.airhand.android.data

import android.os.Build
import android.util.Base64
import android.util.Log
import app.airhand.android.AirhandApp
import app.airhand.android.BuildConfig
import app.airhand.android.core.DirectNetwork
import app.airhand.android.core.UpdateChannel
import app.airhand.android.core.optStringOrNull
import app.airhand.android.host.HostState
import app.airhand.android.ui.SshHostProfile
import app.airhand.android.ui.SshCredentialVault
import org.json.JSONArray
import org.json.JSONObject
import java.io.BufferedReader
import java.io.InputStreamReader
import java.net.HttpURLConnection
import java.net.URL
import java.security.SecureRandom

/**
 * WebDAV 跨端多档案备份、选择性复用与自动同步（与桌面端 `client/src-tauri/src/webdav.rs` 共用 schemaVersion=2）。
 *
 * * 远端存储单一 JSON 文件（默认 `airhand-sync.json`），兼容坚果云、Nextcloud、Alist、群晖、Caddy/Nginx 等；
 * * 每台设备以稳定 `profileId` 独立保存自己的配置与连接列表，互不覆盖；
 * * 恢复或同步时可自由选择来源档案（`__all__` 全部设备汇总 / 指定某台 Windows 或 Android 设备），
 *   并按需勾选：`syncDevices`（被控端连接列表）、`syncServer`（中转服务器与指纹）、`syncSettings`（通用与平台偏好）；
 * * 从其他设备复用连接列表时自动排除本机自身控制码，并将来源设备自身控制码一并纳入候选，实现 A/B/C 互连复用。
 */
object WebDavSync {
    private const val TAG = "airhand"
    const val SCHEMA_VERSION = 2
    const val DEFAULT_REMOTE_FILE = "airhand-sync.json"
    const val SOURCE_ALL = "__all__"
    const val DEFAULT_BACKUP_RETENTION = 5
    const val MIN_BACKUP_RETENTION = 1
    const val MAX_BACKUP_RETENTION = 50
    const val DEFAULT_AUTO_SYNC_INTERVAL_MIN = 30
    private const val AUTO_SYNC_ARCHIVE_COOLDOWN_MS = 60_000L
    private const val TIMEOUT_MS = 15_000

    data class Selection(
        val sourceProfile: String = SOURCE_ALL,
        val syncDevices: Boolean = true,
        val syncServer: Boolean = true,
        val syncSettings: Boolean = true,
        val backupFile: String? = null,
    )

    data class BackupEntry(
        val fileName: String,
        val createdAt: Long,
        val deviceName: String,
        val platform: String,
        val profileCount: Int,
    ) {
        fun toJson(): JSONObject = JSONObject()
            .put("fileName", fileName)
            .put("createdAt", createdAt)
            .put("deviceName", deviceName)
            .put("platform", platform)
            .put("profileCount", profileCount)
    }

    data class TestResult(
        val profiles: List<ProfileSummary> = emptyList(),
        val backups: List<BackupEntry> = emptyList(),
    )

    data class ProfileSummary(
        val profileId: String,
        val deviceName: String,
        val platform: String,
        val hostCode: String?,
        val deviceCount: Int,
        val updatedAt: Long,
        val isSelf: Boolean,
    )

    data class SyncResult(
        val ok: Boolean,
        val message: String,
        val syncedAt: Long = System.currentTimeMillis(),
        val profiles: List<ProfileSummary> = emptyList(),
        val backups: List<BackupEntry> = emptyList(),
        val appliedDevices: Int? = null,
    )

    fun generateProfileId(deviceName: String): String {
        val clean = deviceName.filter { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' }
            .take(16).lowercase().ifEmpty { "device" }
        val bytes = ByteArray(3).also { SecureRandom().nextBytes(it) }
        val suffix = bytes.joinToString("") { "%02x".format(it) }
        return "android-$clean-$suffix"
    }

    fun ensureProfileId(app: AirhandApp): String {
        val existing = app.settings.value.webdavProfileId.trim()
        if (existing.isNotEmpty()) return existing
        val id = generateProfileId(app.settings.deviceName())
        app.settings.update { it.copy(webdavProfileId = id) }
        return id
    }

    fun remoteFileUrl(baseUrl: String, remoteFile: String): String {
        val base = baseUrl.trim()
        require(base.startsWith("http://") || base.startsWith("https://")) {
            "WebDAV URL must start with http:// or https://"
        }
        if (base.lowercase().endsWith(".json")) return base
        val file = remoteFile.trim().trimStart('/').ifEmpty { DEFAULT_REMOTE_FILE }
        return "${base.trimEnd('/')}/$file"
    }

    private fun parentCollectionUrl(fileUrl: String): String? {
        val idx = fileUrl.lastIndexOf('/')
        val schemeEnd = fileUrl.indexOf("://").takeIf { it >= 0 }?.plus(3) ?: return null
        if (idx <= schemeEnd) return null
        return fileUrl.substring(0, idx + 1)
    }

    fun siblingFileUrl(mainFileUrl: String, siblingName: String): String {
        val clean = siblingName.trim().substringAfterLast('/').trim()
        require(clean.isNotEmpty() && clean != "." && clean != ".." && !clean.contains('\\')) {
            "invalid backup snapshot filename"
        }
        val parent = parentCollectionUrl(mainFileUrl) ?: error("cannot resolve WebDAV parent directory")
        return "$parent$clean"
    }

    /** 与桌面端 `webdav.rs::format_utc_compact` 一致的 UTC 紧凑时间戳 `YYYYMMDD-HHMMSS-mmm` */
    fun formatUtcCompact(ms: Long): String {
        val clamped = ms.coerceAtLeast(0L)
        val totalSecs = clamped / 1000L
        val millis = clamped % 1000L
        val secsOfDay = totalSecs % 86_400L
        val hour = secsOfDay / 3600L
        val minute = (secsOfDay % 3600L) / 60L
        val second = secsOfDay % 60L

        val z = totalSecs / 86_400L + 719_468L
        val era = (if (z >= 0L) z else z - 146_096L) / 146_097L
        val doe = z - era * 146_097L
        val yoe = (doe - doe / 1460L + doe / 36_524L - doe / 146_096L) / 365L
        var y = yoe + era * 400L
        val doy = doe - (365L * yoe + yoe / 4L - yoe / 100L)
        val mp = (5L * doy + 2L) / 153L
        val d = doy - (153L * mp + 2L) / 5L + 1L
        val m = if (mp < 10L) mp + 3L else mp - 9L
        if (m <= 2L) y += 1L
        return "%04d%02d%02d-%02d%02d%02d-%03d".format(y, m, d, hour, minute, second, millis)
    }

    fun backupSnapshotFilename(mainFileUrl: String, createdAtMs: Long): String {
        val base = mainFileUrl.substringAfterLast('/').ifBlank { DEFAULT_REMOTE_FILE }
        val stem = when {
            base.endsWith(".json", ignoreCase = true) -> base.dropLast(5)
            else -> base
        }.ifBlank { "airhand-sync" }
        return "$stem.bak-${formatUtcCompact(createdAtMs)}.json"
    }

    fun listBackups(doc: JSONObject): List<BackupEntry> {
        val arr = doc.optJSONArray("backups") ?: return emptyList()
        val seen = HashSet<String>()
        val out = ArrayList<BackupEntry>()
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            val name = o.optString("fileName", "").trim()
            if (name.isEmpty() || !seen.add(name)) continue
            out += BackupEntry(
                fileName = name,
                createdAt = o.optLong("createdAt", 0L),
                deviceName = o.optString("deviceName", ""),
                platform = o.optString("platform", ""),
                profileCount = o.optInt("profileCount", 0),
            )
        }
        return out.sortedWith(compareByDescending<BackupEntry> { it.createdAt }.thenByDescending { it.fileName })
    }

    private fun authHeader(user: String, pass: String): String? {
        if (user.isEmpty() && pass.isEmpty()) return null
        val token = Base64.encodeToString("$user:$pass".toByteArray(Charsets.UTF_8), Base64.NO_WRAP)
        return "Basic $token"
    }

    private fun accountSyncMode(): Boolean = BuildConfig.AUTH_URL.isNotBlank()

    private fun accountRepoUrl(): String {
        val base = EndpointFailover.activeAuthUrl().trimEnd('/')
        require(base.isNotEmpty()) { "AUTH:not_configured" }
        return "$base/v1/repo/$DEFAULT_REMOTE_FILE"
    }

    private fun resolveMainUrl(s: Settings): String =
        if (accountSyncMode()) accountRepoUrl() else remoteFileUrl(s.webdavUrl, s.webdavRemoteFile)

    private fun resolveAuthHeader(s: Settings): String? {
        if (accountSyncMode()) {
            val token = AirhandApp.instance.account.currentToken()
                ?: error("AUTH:unauthorized")
            return "Bearer $token"
        }
        return authHeader(s.webdavUser, s.webdavPassword)
    }

    private fun openConn(urlStr: String, method: String, auth: String?, direct: Boolean = true): HttpURLConnection {
        val url = URL(urlStr)
        val conn = if (direct) DirectNetwork.openConnection(url) else (url.openConnection() as HttpURLConnection)
        conn.requestMethod = method
        conn.connectTimeout = TIMEOUT_MS
        conn.readTimeout = TIMEOUT_MS
        conn.instanceFollowRedirects = !accountSyncMode()
        auth?.let { conn.setRequestProperty("Authorization", it) }
        return conn
    }

    private fun readBody(conn: HttpURLConnection): String {
        val stream = runCatching { conn.inputStream }.getOrElse { conn.errorStream } ?: return ""
        return BufferedReader(InputStreamReader(stream, Charsets.UTF_8)).use { it.readText() }
    }

    private fun <T> withDirectFallback(block: (Boolean) -> T): T =
        try {
            block(true)
        } catch (first: java.io.IOException) {
            if (!accountSyncMode()) throw first
            try {
                block(false)
            } catch (_: java.io.IOException) {
                throw first
            }
        }

    private fun failHttp(code: Int, body: String, auth: String?): Nothing {
        if (accountSyncMode() && (code == 401 || code == 403)) {
            val parsed = runCatching { JSONObject(body) }.getOrNull()
            val o = parsed ?: JSONObject()
            val notice = AccountManager.mapApiError(code, o)
            if (AccountManager.isExplicitAuthRejection(code, o, parsed != null) &&
                auth != null && auth.startsWith("Bearer ")
            ) {
                AirhandApp.instance.account.revokeIfCurrent(auth.removePrefix("Bearer "), notice)
            }
            error(notice)
        }
        error("Cloud sync failed (HTTP $code)")
    }

    fun testConnection(s: Settings): Result<TestResult> = runCatching {
        val fileUrl = resolveMainUrl(s)
        val auth = resolveAuthHeader(s)
        withDirectFallback { direct ->
            val conn = openConn(fileUrl, "GET", auth, direct)
            try {
                when (val code = conn.responseCode) {
                    200 -> {
                        val doc = JSONObject(readBody(conn))
                        TestResult(
                            profiles = listProfiles(doc, s.webdavProfileId),
                            backups = if (accountSyncMode()) emptyList() else listBackups(doc),
                        )
                    }
                    404 -> {
                        if (!accountSyncMode()) {
                            parentCollectionUrl(fileUrl)?.let { parent ->
                                val opt = openConn(parent, "OPTIONS", auth, direct)
                                try {
                                    val st = opt.responseCode
                                    if (st == 401 || st == 403) error("HTTP $st")
                                } finally {
                                    opt.disconnect()
                                }
                            }
                        }
                        TestResult()
                    }
                    401, 403 -> failHttp(code, readBody(conn), auth)
                    else -> failHttp(code, readBody(conn), auth)
                }
            } finally {
                conn.disconnect()
            }
        }
    }

    private fun downloadDocAt(auth: String?, fileUrl: String): JSONObject? {
        return withDirectFallback { direct ->
            val conn = openConn(fileUrl, "GET", auth, direct)
            try {
                when (val code = conn.responseCode) {
                    200 -> JSONObject(readBody(conn))
                    404 -> null
                    401, 403 -> failHttp(code, readBody(conn), auth)
                    else -> failHttp(code, readBody(conn), auth)
                }
            } finally {
                conn.disconnect()
            }
        }
    }

    private fun uploadDocAt(auth: String?, fileUrl: String, doc: JSONObject) {
        val payload = doc.toString().toByteArray(Charsets.UTF_8)

        fun doPut(): Pair<Int, String> = withDirectFallback { direct ->
            val conn = openConn(fileUrl, "PUT", auth, direct)
            try {
                conn.doOutput = true
                conn.setRequestProperty("Content-Type", "application/json; charset=utf-8")
                conn.setFixedLengthStreamingMode(payload.size)
                conn.outputStream.use { it.write(payload) }
                val code = conn.responseCode
                val body = if (code !in 200..299) readBody(conn) else ""
                code to body
            } finally {
                conn.disconnect()
            }
        }

        var (status, respBody) = doPut()
        if (!accountSyncMode() && (status == 404 || status == 409)) {
            parentCollectionUrl(fileUrl)?.let { parent ->
                runCatching {
                    val mk = openConn(parent, "MKCOL", auth, direct = true)
                    try {
                        mk.responseCode
                    } finally {
                        mk.disconnect()
                    }
                }
                val res = doPut()
                status = res.first
                respBody = res.second
            }
        }
        if (status !in 200..299) {
            failHttp(status, respBody, auth)
        }
    }

    private fun deleteRemoteUrl(auth: String?, fileUrl: String) {
        runCatching {
            val conn = openConn(fileUrl, "DELETE", auth, direct = true)
            try {
                conn.responseCode
            } finally {
                conn.disconnect()
            }
        }
    }

    /** 覆盖主文件前按 `webdavBackupRetention` 留存上一版快照并自动删除超额最旧副本（私有账号版严格只留唯一一份） */
    private fun archiveAndPrune(
        s: Settings,
        auth: String?,
        mainUrl: String,
        prevDoc: JSONObject?,
        nextDoc: JSONObject,
        createSnapshot: Boolean,
    ): List<BackupEntry> {
        if (accountSyncMode()) {
            // The account service merges device profiles under a per-account lock.
            // Never echo stale copies of other devices back to the server.
            val profileId = nextDoc.getString("latestProfileId")
            val local = nextDoc.getJSONObject("profiles").getJSONObject(profileId)
            val patch = JSONObject()
                .put("schemaVersion", SCHEMA_VERSION)
                .put("latestProfileId", profileId)
                .put("updatedAt", nextDoc.getLong("updatedAt"))
                .put("profiles", JSONObject().put(profileId, local))
                .put("backups", JSONArray())
            uploadDocAt(auth, mainUrl, patch)
            return emptyList()
        }
        val keepHistory = (s.webdavBackupRetention.coerceIn(MIN_BACKUP_RETENTION, MAX_BACKUP_RETENTION) - 1).coerceAtLeast(0)
        val backups = (prevDoc?.let { listBackups(it) } ?: emptyList()).toMutableList()

        if (createSnapshot && keepHistory > 0 && prevDoc != null) {
            val prevProfiles = prevDoc.optJSONObject("profiles")
            if (prevProfiles != null && prevProfiles.length() > 0) {
                val snapDoc = JSONObject(prevDoc.toString())
                snapDoc.remove("backups")
                val snapTs = prevDoc.optLong("updatedAt", 0L).takeIf { it > 0L } ?: System.currentTimeMillis()
                var fileName = backupSnapshotFilename(mainUrl, snapTs)
                if (backups.any { it.fileName == fileName }) {
                    fileName = backupSnapshotFilename(mainUrl, maxOf(System.currentTimeMillis(), snapTs + 1L))
                }
                val snapUrl = siblingFileUrl(mainUrl, fileName)
                uploadDocAt(auth, snapUrl, snapDoc)

                val latestId = prevDoc.optString("latestProfileId", "")
                var latestProf = prevProfiles.optJSONObject(latestId)
                if (latestProf == null) {
                    var bestTs = Long.MIN_VALUE
                    val keys = prevProfiles.keys()
                    while (keys.hasNext()) {
                        val p = prevProfiles.optJSONObject(keys.next()) ?: continue
                        val ts = p.optLong("updatedAt", 0L)
                        if (ts >= bestTs) {
                            bestTs = ts
                            latestProf = p
                        }
                    }
                }
                backups.add(
                    0,
                    BackupEntry(
                        fileName = fileName,
                        createdAt = snapTs,
                        deviceName = latestProf?.optString("deviceName", "") ?: "",
                        platform = latestProf?.optString("platform", "") ?: "",
                        profileCount = prevProfiles.length(),
                    ),
                )
            }
        }

        val sorted = backups
            .distinctBy { it.fileName }
            .sortedWith(compareByDescending<BackupEntry> { it.createdAt }.thenByDescending { it.fileName })
            .toMutableList()
        while (sorted.size > keepHistory) {
            val expired = sorted.removeAt(sorted.lastIndex)
            runCatching { siblingFileUrl(mainUrl, expired.fileName) }.getOrNull()?.let {
                deleteRemoteUrl(auth, it)
            }
        }

        val arr = JSONArray()
        sorted.forEach { arr.put(it.toJson()) }
        nextDoc.put("backups", arr)
        uploadDocAt(auth, mainUrl, nextDoc)
        return sorted
    }

    fun listProfiles(doc: JSONObject, selfProfileId: String): List<ProfileSummary> {
        val profiles = doc.optJSONObject("profiles") ?: return emptyList()
        val out = ArrayList<ProfileSummary>()
        val keys = profiles.keys()
        while (keys.hasNext()) {
            val id = keys.next()
            val p = profiles.optJSONObject(id) ?: continue
            val pid = p.optString("profileId", id).ifBlank { id }
            out += ProfileSummary(
                profileId = pid,
                deviceName = p.optString("deviceName", pid).ifBlank { pid },
                platform = p.optString("platform", "unknown"),
                hostCode = p.optStringOrNull("hostCode"),
                deviceCount = p.optJSONArray("devices")?.length() ?: 0,
                updatedAt = p.optLong("updatedAt", 0L),
                isSelf = pid == selfProfileId,
            )
        }
        return out.sortedByDescending { it.updatedAt }
    }

    private fun preferenceSections(s: Settings): Map<String, JSONObject> {
        val sharedObj = JSONObject()
            .put("preset", s.preset)
            .put("codec", s.codec)
            .put("audio", s.audio)
            .put("muteHostAudio", s.muteHostAudio)
            .put("avSync", s.avSync)
            .put("hdr", s.hdr)
            .put("adaptiveResolution", s.adaptiveResolution)
            .put("autoPrivacy", s.autoPrivacy)
            .put("showStats", s.showStats)
            .put("devicePreview", s.devicePreview)
            .put("localCursor", s.localCursor)
            .put("autoClipboardSync", s.enableClipboardSync)
            .put("themeMode", s.themeMode.id)
            .put("autoKeyboard", when {
                !s.autoShowKeyboard -> "off"
                s.autoUseVirtualKeyboard -> "virtual"
                else -> "system"
            })

        val androidObj = JSONObject()
            .put("touchMode", s.touchMode.id)
            .put("tvScale", s.tvScale.id)
            .put("phoneScale", s.phoneScale.id)
            .put("navKeys", s.navKeys)
            .put("autoRotate", s.autoRotate)
            .put("reverseWheel", s.reverseWheel)
            .put("wheelSpeed", s.wheelSpeed)
            .put("wheelMode", s.wheelMode.id)
            .put("smoothWheel", s.smoothWheel)
            .put("touchScrollSpeed", s.touchScrollSpeed)
            .put("touchScrollFling", s.touchScrollFling)
            .put("capturePhysicalEsc", s.capturePhysicalEsc)
            .put("keyRemaps", JSONArray(s.keyRemaps.map { it.toJson() }))
            .put("threeFingerDrag", s.threeFingerDrag)
            .put("pinchRemoteZoom", s.pinchRemoteZoom)
            .put("twoFingerSwipeNav", s.twoFingerSwipeNav)
            .put("dualEdgePin", s.dualEdgePin)
            .put("trackpadSensitivity", s.trackpadSensitivity)
            .put("externalPointerToRemote", s.externalPointerToRemote)
            .put("externalKeyboardToRemote", s.externalKeyboardToRemote)
            .put("autoShowKeyboard", s.autoShowKeyboard)
            .put("autoUseVirtualKeyboard", s.autoUseVirtualKeyboard)
            .put("dropOriginalQuality", s.dropOriginalQuality)
            .put("dropAutoPaste", s.dropAutoPaste)
            .put("enableClipboardFileSync", s.enableClipboardFileSync)
            .put("enableTextLinkSend", s.enableTextLinkSend)
            .put("enableClipboardSync", s.enableClipboardSync)
            .put("updateChannel", s.updateChannel.id)
            .put("checkUpdates", s.checkUpdates)
            .put("themeMode", s.themeMode.id)
        return mapOf("shared" to sharedObj, "android" to androidObj)
    }

    internal fun trackSettingsEdits(before: Settings, after: Settings): Settings {
        if (before == after) return after
        val previous = preferenceSections(before)
        val changed = mutableSetOf<String>()
        for ((group, values) in preferenceSections(after)) {
            val old = previous.getValue(group)
            for (key in values.keys()) {
                if (values.opt(key)?.toString() != old.opt(key)?.toString()) changed.add("$group.$key")
            }
        }
        if (changed.isEmpty()) return after
        return after.copy(
            pendingSettings = before.pendingSettings + changed,
            settingsRevision = before.settingsRevision + 1,
        )
    }

    internal fun prepareAccountUpload(local: JSONObject, previous: JSONObject?, s: Settings, backup: Boolean) {
        fun preserve(vararg fields: String) {
            for (field in fields) {
                if (previous != null && previous.has(field)) local.put(field, previous.get(field))
                else local.remove(field)
            }
        }
        if (!s.webdavSyncDevices) {
            preserve("hostCode", "devices", "deletedDevices", "directAddrs", "tailscalePeers", "sshHosts", "deletedSshHosts")
        }
        if (!s.webdavSyncSettings) preserve("shared", "android", "desktop")
        preserve("server")
        val edits = when {
            !s.webdavSyncSettings -> emptyList()
            backup -> listOf("*")
            else -> s.pendingSettings.toList()
        }
        local.put("changedSettings", JSONArray(edits))
    }

    fun buildLocalProfile(
        profileId: String,
        deviceName: String,
        hostCode: String?,
        s: Settings,
        localDevices: List<SavedDevice>,
        deletedDevices: Map<String, Long>,
        nowMs: Long = System.currentTimeMillis(),
        sshHosts: List<SshHostProfile> = emptyList(),
        deletedSshHosts: Map<String, Long> = emptyMap(),
    ): JSONObject {
        val serverObj = if (BuildConfig.LOCK_SERVERS) {
            null
        } else {
            JSONObject()
                .put("server", s.server)
                .put("fingerprint", s.fingerprint)
                .put("trustedServer", s.trustedServer)
                .put("trustedFp", s.trustedFp)
        }
        val preferences = preferenceSections(s)

        val devArr = JSONArray()
        for (d in localDevices) {
            if (!isValidCode(d.code) || d.code == hostCode) continue
            devArr.put(
                JSONObject()
                    .put("code", d.code)
                    .put("alias", d.alias ?: JSONObject.NULL)
                    .put("name", d.hostName)
                    .put("os", d.hostOs)
                    .put("hostKey", d.hostKey ?: JSONObject.NULL)
                    .put("lastUsed", d.lastUsed)
                    .put("swapCtrlCommand", d.swapCtrlCommand)
                    .put("autoUnlock", d.autoUnlock)
                    .put("unlockAutoSubmit", d.unlockAutoSubmit)
                    .put("unlockMethod", d.unlockMethod.wire)
                    .put("group", d.group ?: JSONObject.NULL),
            )
        }

        val delObj = JSONObject()
        deletedDevices.forEach { (k, v) -> if (isValidCode(k)) delObj.put(k, v) }

        val sshArr = JSONArray()
        for (h in sshHosts) sshArr.put(h.toJson())
        val sshDelObj = JSONObject()
        deletedSshHosts.forEach { (k, v) -> sshDelObj.put(k, v) }

        val localDirectAddrs = if (s.webdavSyncDevices) collectLocalDirectAddrs() else emptyList()

        return JSONObject()
            .put("profileId", profileId)
            .put("deviceName", deviceName)
            .put("platform", "android")
            .put("hostCode", hostCode ?: JSONObject.NULL)
            .put("hostOs", "Android ${Build.VERSION.RELEASE ?: ""}".trim())
            .put("updatedAt", nowMs)
            .apply { if (serverObj != null) put("server", serverObj) }
            .put("shared", preferences.getValue("shared"))
            .put("android", preferences.getValue("android"))
            .put("devices", devArr)
            .put("deletedDevices", delObj)
            .put("directAddrs", JSONArray(localDirectAddrs))
            .put("sshHosts", sshArr)
            .put("deletedSshHosts", sshDelObj)
    }

    private fun collectLocalDirectAddrs(): List<String> = runCatching {
        val out = LinkedHashSet<String>()
        val ifaces = java.net.NetworkInterface.getNetworkInterfaces() ?: return@runCatching emptyList()
        while (ifaces.hasMoreElements()) {
            val nif = ifaces.nextElement()
            if (!nif.isUp || nif.isLoopback) continue
            val addrs = nif.inetAddresses
            while (addrs.hasMoreElements()) {
                val addr = addrs.nextElement()
                if (addr is java.net.Inet4Address && !addr.isLoopbackAddress && !addr.isLinkLocalAddress) {
                    val ip = addr.hostAddress ?: continue
                    val b = addr.address
                    val b0 = b[0].toInt() and 0xFF
                    val b1 = b[1].toInt() and 0xFF
                    val isTs = b0 == 100 && (b1 in 64..127)
                    val isPrivate = addr.isSiteLocalAddress
                    if (isTs || isPrivate) out += "$ip:4434"
                }
            }
        }
        out.toList()
    }.getOrDefault(emptyList())

    fun collectPeerDirectAddrs(doc: JSONObject, selfProfileId: String): List<String> {
        val profiles = doc.optJSONObject("profiles") ?: return emptyList()
        val out = LinkedHashSet<String>()
        val keys = profiles.keys()
        while (keys.hasNext()) {
            val id = keys.next()
            val p = profiles.optJSONObject(id) ?: continue
            val pid = p.optString("profileId", id).ifBlank { id }
            if (pid == selfProfileId) continue
            val arr = p.optJSONArray("directAddrs") ?: continue
            for (i in 0 until arr.length()) {
                val a = arr.optString(i, "").trim()
                if (a.isNotEmpty()) out += a
            }
        }
        return out.take(64)
    }

    /** 汇总同账号桌面端上报的 Tailscale 在线节点清单，去重后以 JSON 数组缓存供 Android 完整扫描 SSH */
    fun collectTailscalePeersJson(doc: JSONObject): String {
        val profiles = doc.optJSONObject("profiles") ?: return ""
        val byHost = LinkedHashMap<String, JSONObject>()
        val keys = profiles.keys()
        while (keys.hasNext()) {
            val id = keys.next()
            val p = profiles.optJSONObject(id) ?: continue
            val arr = p.optJSONArray("tailscalePeers") ?: continue
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                val host = o.optString("host", "").trim()
                if (host.isEmpty()) continue
                if (!byHost.containsKey(host)) {
                    byHost[host] = o
                }
            }
        }
        if (byHost.isEmpty()) return ""
        val out = JSONArray()
        byHost.values.take(128).forEach { out.put(it) }
        return out.toString()
    }

    private fun isValidCode(code: String): Boolean =
        code.length == 6 && code.all { it in '0'..'9' } && !code.startsWith('0')

    /**
     * 从远端文档按所选来源档案提取设备列表，自动排除本机自身控制码、纳入来源设备控制码并保留本地 `resume` 凭证。
     */
    fun selectDevices(
        doc: JSONObject,
        sourceProfile: String,
        selfProfileId: String,
        selfHostCode: String?,
        localDevices: List<SavedDevice>,
        localDeleted: Map<String, Long>,
        mergeWithLocal: Boolean,
        nowMs: Long = System.currentTimeMillis(),
    ): List<SavedDevice> {
        val profilesObj = doc.optJSONObject("profiles") ?: return localDevices
        val localMap = localDevices.associateBy { it.code }
        val selected = ArrayList<JSONObject>()
        if (sourceProfile == SOURCE_ALL) {
            val keys = profilesObj.keys()
            while (keys.hasNext()) {
                profilesObj.optJSONObject(keys.next())?.let { selected += it }
            }
        } else {
            val direct = profilesObj.optJSONObject(sourceProfile)
                ?: doc.optStringOrNull("latestProfileId")?.let { profilesObj.optJSONObject(it) }
            if (direct != null) {
                selected += direct
            } else {
                val keys = profilesObj.keys()
                while (keys.hasNext()) {
                    profilesObj.optJSONObject(keys.next())?.let { selected += it }
                }
            }
        }

        val allDeleted = HashMap<String, Long>()
        if (mergeWithLocal) allDeleted.putAll(localDeleted)

        val selfCodes = HashSet<String>()
        selfHostCode?.takeIf { isValidCode(it) }?.let { selfCodes.add(it) }
        profilesObj.optJSONObject(selfProfileId)?.optStringOrNull("hostCode")
            ?.takeIf { isValidCode(it) }
            ?.let { selfCodes.add(it) }

        val candidates = HashMap<String, SavedDevice>()
        fun putCandidate(cand: SavedDevice) {
            if (!isValidCode(cand.code) || cand.code in selfCodes) return
            val existing = candidates[cand.code]
            if (existing == null) {
                candidates[cand.code] = cand
            } else if (cand.lastUsed > existing.lastUsed) {
                candidates[cand.code] = cand.copy(
                    alias = cand.alias ?: existing.alias,
                    group = cand.group ?: existing.group,
                    hostKey = cand.hostKey ?: existing.hostKey,
                    hostName = cand.hostName.ifBlank { existing.hostName },
                    hostOs = cand.hostOs.ifBlank { existing.hostOs },
                )
            } else {
                candidates[cand.code] = existing.copy(
                    alias = existing.alias ?: cand.alias,
                    group = existing.group ?: cand.group,
                    hostKey = existing.hostKey ?: cand.hostKey,
                    hostName = existing.hostName.ifBlank { cand.hostName },
                    hostOs = existing.hostOs.ifBlank { cand.hostOs },
                )
            }
        }

        for (prof in selected) {
            prof.optJSONObject("deletedDevices")?.let { del ->
                val dk = del.keys()
                while (dk.hasNext()) {
                    val code = dk.next()
                    val ts = del.optLong(code, 0L)
                    allDeleted[code] = maxOf(allDeleted[code] ?: 0L, ts)
                }
            }
            val arr = prof.optJSONArray("devices")
            if (arr != null) {
                for (i in 0 until arr.length()) {
                    val o = arr.optJSONObject(i) ?: continue
                    val code = o.optString("code", "").trim()
                    if (!isValidCode(code)) continue
                    putCandidate(
                        SavedDevice(
                            code = code,
                            alias = o.optStringOrNull("alias"),
                            hostName = o.optString("name", o.optString("hostName", "")),
                            hostOs = o.optString("os", o.optString("hostOs", "")),
                            resume = localMap[code]?.resume,
                            lastUsed = o.optLong("lastUsed", 0L),
                            hostKey = o.optStringOrNull("hostKey") ?: localMap[code]?.hostKey,
                            swapCtrlCommand = o.optBoolean("swapCtrlCommand", localMap[code]?.swapCtrlCommand ?: false),
                            autoUnlock = o.optBoolean("autoUnlock", localMap[code]?.autoUnlock ?: false),
                            unlockAutoSubmit = o.optBoolean("unlockAutoSubmit", localMap[code]?.unlockAutoSubmit ?: true),
                            unlockMethod = o.optStringOrNull("unlockMethod")?.let { UnlockMethod.of(it) }
                                ?: localMap[code]?.unlockMethod
                                ?: UnlockMethod.AUTO,
                            group = o.optStringOrNull("group")?.trim()?.ifEmpty { null }
                                ?: localMap[code]?.group,
                        ),
                    )
                }
            }
            val pid = prof.optString("profileId", "")
            val hc = prof.optStringOrNull("hostCode")
            if (pid != selfProfileId && hc != null && isValidCode(hc) && hc !in selfCodes) {
                val localDev = localMap[hc]
                putCandidate(
                    SavedDevice(
                        code = hc,
                        alias = localDev?.alias,
                        hostName = prof.optString("deviceName", ""),
                        hostOs = prof.optString("hostOs", ""),
                        resume = localDev?.resume,
                        lastUsed = minOf(prof.optLong("updatedAt", 0L), nowMs),
                        hostKey = prof.optStringOrNull("hostKey") ?: localDev?.hostKey,
                        swapCtrlCommand = localDev?.swapCtrlCommand ?: false,
                        autoUnlock = localDev?.autoUnlock ?: false,
                        unlockAutoSubmit = localDev?.unlockAutoSubmit ?: true,
                        unlockMethod = localDev?.unlockMethod ?: UnlockMethod.AUTO,
                        group = localDev?.group,
                    ),
                )
            }
        }

        val out = HashMap<String, SavedDevice>()
        if (mergeWithLocal) {
            for (d in localDevices) {
                if (d.code in selfCodes) continue
                val delTs = allDeleted[d.code]
                if (delTs != null && delTs > d.lastUsed) continue
                out[d.code] = d
            }
        }

        for ((code, remote) in candidates) {
            if (mergeWithLocal) {
                val delTs = allDeleted[code]
                if (delTs != null && delTs > remote.lastUsed) continue
            }
            val cur = out[code]
            out[code] = if (cur == null) {
                remote
            } else if (remote.lastUsed > cur.lastUsed) {
                // 解锁凭据仅加密存放在本机 AndroidKeyStore，不经云端同步；合并同步时必须保留本机解锁偏好，防止被云端旧记录或电脑端档案覆盖回 false
                remote.copy(
                    resume = cur.resume,
                    alias = remote.alias ?: cur.alias,
                    group = remote.group ?: cur.group,
                    hostKey = remote.hostKey ?: cur.hostKey,
                    autoUnlock = if (mergeWithLocal) cur.autoUnlock else remote.autoUnlock,
                    unlockAutoSubmit = if (mergeWithLocal) cur.unlockAutoSubmit else remote.unlockAutoSubmit,
                    unlockMethod = if (mergeWithLocal) cur.unlockMethod else remote.unlockMethod,
                )
            } else {
                cur.copy(
                    alias = cur.alias ?: remote.alias,
                    group = cur.group ?: remote.group,
                    hostKey = cur.hostKey ?: remote.hostKey,
                )
            }
        }

        return out.values.sortedByDescending { it.lastUsed }.take(DeviceStore.MAX)
    }

    /** 从远端文档按所选来源档案合并 SSH / Linux 服务器列表（与桌面端 `webdav.rs::select_ssh_hosts` 完全一致） */
    fun selectSshHosts(
        doc: JSONObject,
        sourceProfile: String,
        localHosts: List<SshHostProfile>,
        localDeleted: Map<String, Long>,
        mergeWithLocal: Boolean,
    ): Pair<List<SshHostProfile>, Map<String, Long>> {
        val profilesObj = doc.optJSONObject("profiles") ?: return localHosts to localDeleted
        val selected = ArrayList<JSONObject>()
        if (sourceProfile == SOURCE_ALL) {
            val keys = profilesObj.keys()
            while (keys.hasNext()) {
                profilesObj.optJSONObject(keys.next())?.let { selected += it }
            }
        } else {
            val direct = profilesObj.optJSONObject(sourceProfile)
                ?: doc.optStringOrNull("latestProfileId")?.let { profilesObj.optJSONObject(it) }
            if (direct != null) {
                selected += direct
            } else {
                val keys = profilesObj.keys()
                while (keys.hasNext()) {
                    profilesObj.optJSONObject(keys.next())?.let { selected += it }
                }
            }
        }

        val allDeleted = HashMap<String, Long>()
        if (mergeWithLocal) allDeleted.putAll(localDeleted)

        val byId = HashMap<String, SshHostProfile>()
        if (mergeWithLocal) {
            for (h in localHosts) {
                if (h.id.isNotBlank() && h.host.isNotBlank()) byId[h.id] = h
            }
        }

        for (prof in selected) {
            prof.optJSONObject("deletedSshHosts")?.let { del ->
                val dk = del.keys()
                while (dk.hasNext()) {
                    val id = dk.next()
                    val ts = del.optLong(id, 0L)
                    allDeleted[id] = maxOf(allDeleted[id] ?: 0L, ts)
                }
            }
            val arr = prof.optJSONArray("sshHosts") ?: continue
            for (i in 0 until arr.length()) {
                val incoming = arr.optJSONObject(i)?.let { SshHostProfile.parse(it) } ?: continue
                val local = localHosts.firstOrNull {
                    it.id == incoming.id && it.endpointKey() == incoming.endpointKey()
                } ?: localHosts.firstOrNull { it.endpointKey() == incoming.endpointKey() }
                val h = if (local != null && SshCredentialVault.hasCredentials(local)) {
                    SshCredentialVault.copyCredentials(local, incoming)
                } else {
                    incoming
                }
                val cur = byId[h.id]
                if (cur == null || h.effectiveTs() > cur.effectiveTs()) {
                    byId[h.id] = h
                }
            }
        }

        if (mergeWithLocal) {
            val it = byId.entries.iterator()
            while (it.hasNext()) {
                val (id, h) = it.next()
                val delTs = allDeleted[id]
                if (delTs != null && delTs > h.effectiveTs()) {
                    it.remove()
                }
            }
        }

        val byEndpoint = HashMap<String, SshHostProfile>()
        for (h in byId.values) {
            val ep = h.endpointKey()
            val cur = byEndpoint[ep]
            if (cur == null || h.effectiveTs() > cur.effectiveTs()) {
                byEndpoint[ep] = h
            }
        }

        val merged = byEndpoint.values.sortedByDescending { it.effectiveTs() }.take(100)
        return merged to allDeleted
    }

    /** 按勾选范围把远端档案中的服务器与配置合并到本地 Settings（保留本地 WebDAV 凭据、identity 等私密字段） */
    fun applySettingsFromDoc(
        current: Settings,
        doc: JSONObject,
        selection: Selection,
        pending: Set<String> = emptySet(),
        restore: Boolean = false,
    ): Settings {
        val profilesObj = doc.optJSONObject("profiles") ?: return current
        fun pickProfile(): JSONObject? {
            if (selection.sourceProfile != SOURCE_ALL) {
                return profilesObj.optJSONObject(selection.sourceProfile)
            }
            doc.optStringOrNull("latestProfileId")?.let { profilesObj.optJSONObject(it) }?.let { return it }
            var best: JSONObject? = null
            var bestTs = Long.MIN_VALUE
            val keys = profilesObj.keys()
            while (keys.hasNext()) {
                val p = profilesObj.optJSONObject(keys.next()) ?: continue
                val ts = p.optLong("updatedAt", 0L)
                if (ts > bestTs) {
                    bestTs = ts
                    best = p
                }
            }
            return best
        }

        fun pickLatestWith(field: String): JSONObject? {
            var best: JSONObject? = null
            var bestTs = Long.MIN_VALUE
            val keys = profilesObj.keys()
            while (keys.hasNext()) {
                val p = profilesObj.optJSONObject(keys.next()) ?: continue
                val sub = p.optJSONObject(field) ?: continue
                val ts = p.optLong("updatedAt", 0L)
                if (ts > bestTs) {
                    bestTs = ts
                    best = sub
                }
            }
            return best
        }

        val primary = pickProfile()
        var next = current

        if (selection.syncServer && !BuildConfig.LOCK_SERVERS) {
            val srv = primary?.optJSONObject("server") ?: pickLatestWith("server")
            if (srv != null) {
                val addr = srv.optString("server", "").trim()
                val fp = srv.optString("fingerprint", "").trim()
                val tsrv = srv.optString("trustedServer", "").trim()
                val tfp = srv.optString("trustedFp", "").trim()
                if (addr.isNotEmpty()) {
                    next = next.copy(
                        server = addr,
                        fingerprint = fp,
                        trustedServer = tsrv,
                        trustedFp = tfp,
                    )
                }
            }
        }

        if (selection.syncSettings) {
            val canonical = doc.optJSONObject("preferences")?.takeIf { selection.sourceProfile == SOURCE_ALL }
            fun section(group: String, legacy: JSONObject?): JSONObject? {
                val values = canonical?.optJSONObject(group) ?: legacy ?: return null
                if (pending.isEmpty()) return values
                return JSONObject().apply {
                    for (key in values.keys()) {
                        if ("$group.$key" !in pending) put(key, values.get(key))
                    }
                }
            }
            val shared = section("shared", primary?.optJSONObject("shared") ?: pickLatestWith("shared"))
            if (shared != null) {
                next = next.copy(
                    preset = shared.optString("preset", next.preset).ifBlank { next.preset },
                    codec = shared.optString("codec", next.codec),
                    audio = shared.optBoolean("audio", next.audio),
                    muteHostAudio = shared.optBoolean("muteHostAudio", next.muteHostAudio),
                    avSync = shared.optBoolean("avSync", next.avSync),
                    hdr = shared.optBoolean("hdr", next.hdr),
                    adaptiveResolution = shared.optBoolean("adaptiveResolution", next.adaptiveResolution),
                    autoPrivacy = shared.optBoolean("autoPrivacy", next.autoPrivacy),
                    showStats = shared.optBoolean("showStats", next.showStats),
                    devicePreview = shared.optBoolean("devicePreview", next.devicePreview),
                    localCursor = shared.optBoolean("localCursor", next.localCursor),
                )
            }
            val android = section("android", primary?.optJSONObject("android")
                ?: if (selection.sourceProfile == SOURCE_ALL) pickLatestWith("android") else null)
            if (android != null) {
                val remapsArr = android.optJSONArray("keyRemaps")
                val remaps = if (remapsArr != null) {
                    (0 until remapsArr.length()).mapNotNull { i ->
                        remapsArr.optJSONObject(i)?.let { KeyRemapRule.parse(it) }
                    }
                } else next.keyRemaps
                next = next.copy(
                    touchMode = TouchMode.of(android.optStringOrNull("touchMode") ?: next.touchMode.id),
                    tvScale = ScaleMode.of(android.optStringOrNull("tvScale") ?: next.tvScale.id),
                    phoneScale = ScaleMode.of(android.optStringOrNull("phoneScale") ?: next.phoneScale.id),
                    navKeys = android.optBoolean("navKeys", next.navKeys),
                    autoRotate = android.optBoolean("autoRotate", next.autoRotate),
                    reverseWheel = android.optBoolean("reverseWheel", next.reverseWheel),
                    wheelSpeed = android.optInt("wheelSpeed", next.wheelSpeed)
                        .takeIf { it in Settings.WHEEL_SPEED_MIN..Settings.WHEEL_SPEED_MAX } ?: next.wheelSpeed,
                    wheelMode = WheelMode.of(android.optStringOrNull("wheelMode") ?: next.wheelMode.id),
                    smoothWheel = android.optBoolean("smoothWheel", next.smoothWheel),
                    touchScrollSpeed = android.optInt("touchScrollSpeed", next.touchScrollSpeed)
                        .takeIf { it in Settings.TOUCH_SCROLL_MIN..Settings.TOUCH_SCROLL_MAX } ?: next.touchScrollSpeed,
                    touchScrollFling = android.optBoolean("touchScrollFling", next.touchScrollFling),
                    capturePhysicalEsc = android.optBoolean("capturePhysicalEsc", next.capturePhysicalEsc),
                    keyRemaps = remaps,
                    threeFingerDrag = android.optBoolean("threeFingerDrag", next.threeFingerDrag),
                    pinchRemoteZoom = android.optBoolean("pinchRemoteZoom", next.pinchRemoteZoom),
                    twoFingerSwipeNav = android.optBoolean("twoFingerSwipeNav", next.twoFingerSwipeNav),
                    dualEdgePin = android.optBoolean("dualEdgePin", next.dualEdgePin),
                    trackpadSensitivity = android.optInt("trackpadSensitivity", next.trackpadSensitivity)
                        .takeIf { it in Settings.TRACKPAD_SENS_MIN..Settings.TRACKPAD_SENS_MAX } ?: next.trackpadSensitivity,
                    externalPointerToRemote = android.optBoolean("externalPointerToRemote", next.externalPointerToRemote),
                    externalKeyboardToRemote = android.optBoolean("externalKeyboardToRemote", next.externalKeyboardToRemote),
                    autoShowKeyboard = android.optBoolean("autoShowKeyboard", next.autoShowKeyboard),
                    autoUseVirtualKeyboard = android.optBoolean("autoUseVirtualKeyboard", next.autoUseVirtualKeyboard),
                    dropOriginalQuality = android.optBoolean("dropOriginalQuality", next.dropOriginalQuality),
                    dropAutoPaste = android.optBoolean("dropAutoPaste", next.dropAutoPaste),
                    enableClipboardFileSync = android.optBoolean("enableClipboardFileSync", next.enableClipboardFileSync),
                    enableTextLinkSend = android.optBoolean("enableTextLinkSend", next.enableTextLinkSend),
                    enableClipboardSync = android.optBoolean("enableClipboardSync", next.enableClipboardSync),
                    updateChannel = UpdateChannel.of(android.optStringOrNull("updateChannel") ?: next.updateChannel.id),
                    checkUpdates = android.optBoolean("checkUpdates", next.checkUpdates),
                    themeMode = ThemeMode.of(android.optStringOrNull("themeMode") ?: next.themeMode.id),
                )
            }
            // Prefer cross-platform fields over platform-specific legacy aliases.
            val legacyDesktop = if (canonical == null) primary?.optJSONObject("desktop") else null
            val theme = shared?.optStringOrNull("themeMode") ?: legacyDesktop?.optStringOrNull("themeMode")
            val keyboard = shared?.optStringOrNull("autoKeyboard") ?: legacyDesktop?.optStringOrNull("autoKeyboard")
            next = next.copy(
                themeMode = if ("shared.themeMode" in pending) current.themeMode else ThemeMode.of(theme ?: next.themeMode.id),
                enableClipboardSync = if ("shared.autoClipboardSync" in pending) current.enableClipboardSync
                    else shared?.optBoolean("autoClipboardSync", next.enableClipboardSync) ?: next.enableClipboardSync,
            )
            if ("shared.autoKeyboard" in pending) {
                next = next.copy(autoShowKeyboard = current.autoShowKeyboard, autoUseVirtualKeyboard = current.autoUseVirtualKeyboard)
            } else if (keyboard in listOf("off", "virtual", "system")) {
                next = next.copy(
                    autoShowKeyboard = keyboard != "off",
                    autoUseVirtualKeyboard = if (keyboard == "off") next.autoUseVirtualKeyboard else keyboard == "virtual",
                )
            }
            if (restore && current.pendingSettings.isNotEmpty()) {
                // A partial backup only supersedes the keys it actually supplied.
                val remaining = current.pendingSettings.filterTo(mutableSetOf()) { field ->
                    val key = field.substringAfter('.')
                    val values = if (field.startsWith("shared.")) shared else android
                    val supplied = when (field) {
                        "shared.themeMode", "android.themeMode" -> theme != null || android?.has("themeMode") == true
                        "shared.autoClipboardSync", "android.enableClipboardSync" ->
                            shared?.has("autoClipboardSync") == true || android?.has("enableClipboardSync") == true
                        "shared.autoKeyboard", "android.autoShowKeyboard", "android.autoUseVirtualKeyboard" ->
                            keyboard in listOf("off", "virtual", "system") || android?.has("autoShowKeyboard") == true
                        else -> values?.has(key) == true && !values.isNull(key)
                    }
                    !supplied
                }
                next = next.copy(pendingSettings = remaining)
            }
        }
        return next
    }

    /** Capture the account before queueing. Network I/O never holds the session lock. */
    fun backup(app: AirhandApp, scope: Any = app.account.syncScope): Result<SyncResult> =
        sync(app, scope, selection = null, upload = true, merge = false, pushLocalSettings = true)

    internal fun acknowledgeSettings(current: Settings, snapshot: Settings, applied: Boolean): Settings {
        if (!applied || !snapshot.webdavSyncSettings || !current.webdavSyncSettings ||
            current.settingsRevision != snapshot.settingsRevision) return current
        return current.copy(pendingSettings = emptySet())
    }

    /**
     * 判断在自动/合并同步时是否应使用远端设置覆盖本机设置：
     * - 绝不用本机自己更旧的云端档案覆盖刚刚修改的本地设置（避免关闭自动旋转等开关后几秒又被自动同步改回旧值）；
     * - 当用户明确选择了其它特定设备档案，或其它设备在本地上次同步之后推送了更新的档案时才拉取覆盖。
     */
    fun shouldPullRemoteSettingsOnMerge(
        doc: JSONObject,
        selection: Selection,
        selfProfileId: String,
        localLastSyncAt: Long,
    ): Boolean {
        val profiles = doc.optJSONObject("profiles") ?: return false
        val targetId = if (selection.sourceProfile != SOURCE_ALL) {
            selection.sourceProfile
        } else {
            val latestId = doc.optString("latestProfileId", "")
            if (latestId.isNotEmpty() && profiles.has(latestId)) {
                latestId
            } else {
                var bestId: String? = null
                var bestTs = Long.MIN_VALUE
                val keys = profiles.keys()
                while (keys.hasNext()) {
                    val k = keys.next()
                    val ts = profiles.optJSONObject(k)?.optLong("updatedAt", 0L) ?: 0L
                    if (ts >= bestTs) {
                        bestTs = ts
                        bestId = k
                    }
                }
                bestId ?: return false
            }
        }
        val prof = profiles.optJSONObject(targetId) ?: return false
        val pid = prof.optString("profileId", targetId).ifBlank { targetId }
        if (pid == selfProfileId) return false
        val updatedAt = prof.optLong("updatedAt", 0L)
        if (selection.sourceProfile != SOURCE_ALL) {
            return localLastSyncAt <= 0L || updatedAt > localLastSyncAt
        }
        return updatedAt > localLastSyncAt
    }

    /** Explicit restore replaces local data. A live notification only merges remote changes. */
    fun pullOrSync(
        app: AirhandApp,
        selection: Selection,
        uploadAfterMerge: Boolean,
        pushLocalSettings: Boolean = false,
        mergeWithLocal: Boolean = uploadAfterMerge,
        scope: Any = app.account.syncScope,
    ): Result<SyncResult> = sync(app, scope, selection, uploadAfterMerge, mergeWithLocal, pushLocalSettings)

    private fun sync(
        app: AirhandApp,
        scope: Any,
        selection: Selection?,
        upload: Boolean,
        merge: Boolean,
        pushLocalSettings: Boolean,
    ): Result<SyncResult> = runCatching {
        synchronized(scope) {
            val (pid, settings, auth) = app.account.withSyncScope(scope) {
                val profileId = ensureProfileId(app)
                val current = app.settings.value
                if (accountSyncMode() && selection != null) {
                    check(selection.syncDevices == current.webdavSyncDevices &&
                        selection.syncSettings == current.webdavSyncSettings && !selection.syncServer) {
                        "sync settings changed"
                    }
                }
                Triple(profileId, current, resolveAuthHeader(current))
            }
            val mainUrl = resolveMainUrl(settings)
            val prevDoc = downloadDocAt(auth, mainUrl)
            if (prevDoc == null && !upload) {
                error(if (accountSyncMode()) "no cloud backup found for this account yet" else "no backup found on WebDAV server")
            }
            val snapName = selection?.backupFile?.trim()?.takeIf { !accountSyncMode() && !upload && it.isNotEmpty() }
            val sourceDoc = if (snapName != null) {
                downloadDocAt(auth, siblingFileUrl(mainUrl, snapName))
                    ?: error("selected backup snapshot not found on WebDAV")
            } else {
                prevDoc
            }
            val now = System.currentTimeMillis()
            val doc = prevDoc?.let { JSONObject(it.toString()) } ?: JSONObject()
            var appliedCount: Int? = null
            val latest = app.account.withSyncScope(scope) {
                val active = app.settings.value
                check(settings.webdavSyncDevices == active.webdavSyncDevices &&
                    settings.webdavSyncSettings == active.webdavSyncSettings) { "sync settings changed" }
                val hostCode = HostState.flow.value.code?.takeIf { isValidCode(it) }
                    ?: app.hostCodes.load()?.code?.let { "%06d".format(it) }
                    ?: sourceDoc?.optJSONObject("profiles")?.optJSONObject(pid)?.optStringOrNull("hostCode")
                        ?.takeIf { isValidCode(it) }
                if (sourceDoc != null && selection != null) {
                    if (selection.syncDevices) {
                        val merged = selectDevices(
                            sourceDoc, selection.sourceProfile, pid, hostCode,
                            app.devices.flow.value, app.devices.deletedMap(), merge, now,
                        )
                        val (localSsh, localSshDel) = app.ssh.snapshotForSync()
                        val (mergedSsh, mergedSshDel) = selectSshHosts(
                            sourceDoc, selection.sourceProfile, localSsh, localSshDel, merge,
                        )
                        app.ssh.replaceFromSync(mergedSsh, mergedSshDel)
                        app.devices.replaceAll(merged)
                        appliedCount = merged.size
                    }
                    val preserveLocal = pushLocalSettings || active.pendingSettings.isNotEmpty() || active != settings
                    val applySettings = !merge || accountSyncMode() || (!preserveLocal &&
                        shouldPullRemoteSettingsOnMerge(sourceDoc, selection, pid, settings.webdavLastSyncAt))
                    if (applySettings && (selection.syncServer || selection.syncSettings)) {
                        app.updateSettings(skipAutoSync = true) { cur ->
                            val restore = !merge && cur.settingsRevision == settings.settingsRevision
                            val pending = if (restore) emptySet() else cur.pendingSettings
                            applySettingsFromDoc(cur, sourceDoc, selection, pending, restore)
                        }
                    }
                }
                val current = app.settings.value
                if (upload) {
                    val profiles = doc.optJSONObject("profiles") ?: JSONObject().also { doc.put("profiles", it) }
                    val (sshHosts, deletedSshHosts) = app.ssh.snapshotForSync()
                    val localProf = buildLocalProfile(
                        profileId = pid,
                        deviceName = app.settings.deviceName(),
                        hostCode = hostCode,
                        s = current,
                        localDevices = app.devices.flow.value,
                        deletedDevices = app.devices.deletedMap(),
                        sshHosts = sshHosts,
                        deletedSshHosts = deletedSshHosts,
                        nowMs = now,
                    )
                    if (accountSyncMode()) {
                        prepareAccountUpload(localProf, profiles.optJSONObject(pid), current, backup = selection == null)
                    }
                    profiles.put(pid, localProf)
                    doc.put("schemaVersion", SCHEMA_VERSION)
                    doc.put("updatedAt", now)
                    doc.put("latestProfileId", pid)
                }
                current
            }
            val backups = if (upload) {
                app.account.withSyncScope(scope) {
                    val active = app.settings.value
                    check(active.webdavSyncDevices == latest.webdavSyncDevices &&
                        active.webdavSyncSettings == latest.webdavSyncSettings) { "sync settings changed" }
                    check(resolveAuthHeader(latest) == auth)
                }
                val prevUpdated = prevDoc?.optLong("updatedAt", 0L) ?: 0L
                val archive = selection == null || (prevUpdated > 0L && now - prevUpdated >= AUTO_SYNC_ARCHIVE_COOLDOWN_MS)
                archiveAndPrune(latest, auth, mainUrl, prevDoc, doc, createSnapshot = archive)
            } else {
                listBackups(doc)
            }
            val peerDirects = if (latest.webdavSyncDevices) collectPeerDirectAddrs(doc, pid) else emptyList()
            val tsPeersJson = if (latest.webdavSyncDevices) collectTailscalePeersJson(doc) else ""
            app.account.withSyncScope(scope) {
                app.settings.update {
                    val written = upload && (selection == null || selection.syncSettings)
                    acknowledgeSettings(it, latest, written).copy(
                        webdavLastSyncAt = now,
                        cachedPeerDirectAddrs = peerDirects,
                        cachedTailscalePeersJson = tsPeersJson,
                    )
                }
            }
            SyncResult(
                ok = true,
                message = when {
                    selection == null -> "backup_ok"
                    merge -> "sync_ok"
                    else -> "restore_ok"
                },
                syncedAt = now,
                profiles = listProfiles(doc, pid),
                backups = if (accountSyncMode()) emptyList() else backups,
                appliedDevices = appliedCount,
            )
        }
    }.onFailure {
        Log.w(TAG, "WebDAV sync failed: $it")
    }
}
