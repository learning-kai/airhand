package app.airhand.android.ui

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import android.util.Base64
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.Send
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.History
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.KeyboardArrowDown
import androidx.compose.material.icons.outlined.KeyboardArrowRight
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material.icons.outlined.UploadFile
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import app.airhand.android.AirhandApp
import app.airhand.android.R
import app.airhand.android.core.ClipFiles
import app.airhand.android.core.Native
import app.airhand.android.ui.theme.LocalAirhandDark
import app.airhand.android.ui.theme.Mono
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

private const val SSH_SENTINEL = " "

private data class SshPalette(
    val isDark: Boolean,
    val bg: Color,
    val bar: Color,
    val subBar: Color,
    val card: Color,
    val border: Color,
    val accent: Color,
    val accentBg: Color,
    val accentFg: Color,
    val good: Color,
    val goodBg: Color,
    val goodFg: Color,
    val danger: Color,
    val dangerBg: Color,
    val dangerFg: Color,
    val text: Color,
    val muted: Color,
    val ghost: Color,
)

@Composable
private fun rememberSshPalette(): SshPalette {
    val isDark = LocalAirhandDark.current
    val cs = MaterialTheme.colorScheme
    return if (isDark) {
        SshPalette(
            isDark = true,
            bg = Color(0xFF121722),
            bar = Color(0xFF1A2130),
            subBar = Color(0xFF161C2A),
            card = Color(0xFF232C40),
            border = Color(0xFF313C54),
            accent = Color(0xFF5B89F4),
            accentBg = Color(0xFF213659),
            accentFg = Color(0xFF9AC0FF),
            good = Color(0xFF4CD3A5),
            goodBg = Color(0xFF193C32),
            goodFg = Color(0xFF8BE5C4),
            danger = Color(0xFFF27C8D),
            dangerBg = Color(0xFF3E222B),
            dangerFg = Color(0xFFFCA5B2),
            text = Color(0xFFEEF3FA),
            muted = Color(0xFF94A3BD),
            ghost = Color(0xFF6B7B99),
        )
    } else {
        SshPalette(
            isDark = false,
            bg = cs.background,
            bar = cs.surface,
            subBar = cs.surfaceContainerLow,
            card = cs.surfaceContainerHigh,
            border = cs.outlineVariant,
            accent = cs.primary,
            accentBg = cs.primaryContainer,
            accentFg = cs.onPrimaryContainer,
            good = Color(0xFF16A34A),
            goodBg = Color(0xFFDCFCE7),
            goodFg = Color(0xFF15803D),
            danger = cs.error,
            dangerBg = cs.errorContainer,
            dangerFg = cs.onErrorContainer,
            text = cs.onSurface,
            muted = cs.onSurfaceVariant,
            ghost = Color(0xFF94A3B8),
        )
    }
}

data class DiscoveredSshPeer(
    val hostname: String,
    val host: String,
    val port: Int = 22,
    val sshOpen: Boolean = false,
    val tailscaleSsh: Boolean = false,
    val banner: String? = null,
    val rttMs: Int? = null,
    val network: String = "tailscale",
    val os: String = "",
)

private fun extractBareHostFromAddr(raw: String): String {
    val s = raw.trim()
    if (s.isEmpty()) return ""
    if (s.startsWith("[")) {
        val end = s.indexOf(']')
        return if (end > 1) s.substring(1, end) else s
    }
    val colons = s.count { it == ':' }
    return if (colons == 1) s.substringBefore(':') else s
}

/**
 * 并发探测 Tailscale / 局域网 / 已缓存节点中开放 SSH (22) 端口的服务器：
 * 1. 优先读取同账号桌面端云同步共享的完整 Tailscale 节点清单（`cachedTailscalePeersJson`），
 *    彻底解决无 Root Android 无法直接调用 `tailscale status --json` 导致的漏扫；
 * 2. 合并已保存 SSH 主机、Airhand 直连缓存、局域网/Tailscale 发现结果与用户输入目标；
 * 3. 由 Rust `sshProbeTargets` 并发 TCP 握手（3s 超时兼容海外 DERP）并抓取 `SSH-2.0-...` Banner 与 RTT。
 */
suspend fun discoverAndroidSshPeers(
    app: AirhandApp,
    extraInput: String = "",
): List<DiscoveredSshPeer> = withContext(Dispatchers.IO) {
    val labelByHost = LinkedHashMap<String, String>()
    val portByHost = LinkedHashMap<String, Int>()
    val tsSshHint = HashSet<String>()
    val osByHost = HashMap<String, String>()

    fun addCandidate(
        rawHost: String,
        label: String? = null,
        port: Int = 22,
        isTsSsh: Boolean = false,
        os: String = "",
    ) {
        val h = extractBareHostFromAddr(rawHost)
        if (h.isBlank() || h == "127.0.0.1" || h == "::1" || h.equals("localhost", ignoreCase = true)) return
        if (!labelByHost.containsKey(h)) {
            labelByHost[h] = label?.takeIf { it.isNotBlank() } ?: h
            portByHost[h] = port.coerceIn(1, 65535)
        } else if (!label.isNullOrBlank() && labelByHost[h] == h) {
            labelByHost[h] = label
        }
        if (isTsSsh) tsSshHint.add(h)
        if (os.isNotBlank() && !osByHost.containsKey(h)) osByHost[h] = os
    }

    // 1. 用户当前输入（支持 user@host[:port] 或逗号/空格分隔的多个 IP）
    extraInput.split(',', ' ', '\n').forEach { token ->
        val parsed = parseQuickSshTarget(token)
        if (parsed != null) addCandidate(parsed.second, parsed.second, parsed.third)
    }
    // 2. 同账号桌面端同步上来的完整 Tailscale 在线节点清单（解决 Android 无 Tailscale CLI 问题）
    val cachedTs = app.settings.value.cachedTailscalePeersJson
    if (cachedTs.isNotBlank()) {
        runCatching {
            val arr = JSONArray(cachedTs)
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                val host = o.optString("host", "").trim()
                if (host.isEmpty()) continue
                val hostname = o.optString("hostname", "").trim().ifEmpty { host }
                val port = o.optInt("port", 22).coerceIn(1, 65535)
                val tsSsh = o.optBoolean("tailscaleSsh", false)
                val os = o.optString("os", "")
                addCandidate(host, hostname, port, isTsSsh = tsSsh, os = os)
            }
        }
    }
    // 3. 已保存的 SSH 主机
    app.ssh.hosts.forEach { addCandidate(it.host, it.name, it.port, isTsSsh = it.authType == "none") }
    // 4. 缓存的 Tailscale / 局域网直连地址
    app.settings.value.cachedPeerDirectAddrs.forEach { addCandidate(it) }
    // 5. 实时 LAN / Tailscale 发现（650ms 快速探测）
    val hints = buildList {
        addAll(app.settings.value.cachedPeerDirectAddrs)
        app.devices.flow.value.forEach { d -> d.hostName.trim().takeIf { it.isNotEmpty() }?.let { add(it) } }
    }.distinct()
    runCatching { app.controller.discoverLan(650, hints) }.getOrNull().orEmpty().forEach { h ->
        h.addrs.forEach { addr -> addCandidate(addr, h.hostName, 22, os = h.os) }
    }
    // 6. 已知设备主机名（在开启 Tailscale MagicDNS 时可直接解析）
    app.devices.flow.value.forEach { d ->
        val hn = d.hostName.trim()
        if (hn.isNotEmpty() && !hn.contains(' ')) addCandidate(hn, d.title().ifBlank { hn }, 22, os = d.hostOs)
    }

    if (labelByHost.isEmpty()) return@withContext emptyList()

    val targetsArr = JSONArray()
    labelByHost.keys.take(128).forEach { host ->
        targetsArr.put(
            JSONObject()
                .put("host", host)
                .put("port", portByHost[host] ?: 22)
                .put("hostname", labelByHost[host] ?: host)
                .put("os", osByHost[host] ?: ""),
        )
    }

    val raw = runCatching { Native.sshProbeTargets(targetsArr.toString()) }.getOrNull().orEmpty()
    val arr = runCatching { JSONArray(raw) }.getOrNull() ?: return@withContext emptyList()
    buildList {
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            val host = o.optString("host")
            if (host.isBlank()) continue
            val sshOpen = o.optBoolean("sshOpen", false)
            // 仅返回真正在当前网络下验证通过 `SSH-` 协议横幅的可达节点（关闭 Tailscale 时不显示不可达缓存节点）
            if (!sshOpen) continue
            val banner = if (o.isNull("banner")) null else o.optString("banner").takeIf { it.isNotBlank() }
            val rtt = if (o.isNull("rttMs")) null else o.optInt("rttMs")
            val tsSsh = o.optBoolean("tailscaleSsh", false) || tsSshHint.contains(host)
            add(
                DiscoveredSshPeer(
                    hostname = labelByHost[host] ?: o.optString("hostname", host).ifBlank { host },
                    host = host,
                    port = o.optInt("port", 22),
                    sshOpen = true,
                    tailscaleSsh = tsSsh,
                    banner = banner,
                    rttMs = rtt,
                    network = classifySshNetwork(host),
                    os = osByHost[host] ?: o.optString("os", ""),
                ),
            )
        }
    }.sortedWith(
        compareByDescending<DiscoveredSshPeer> { it.sshOpen }
            .thenByDescending { it.tailscaleSsh }
            .thenBy { it.rttMs ?: Int.MAX_VALUE },
    )
}

data class SshJumpHost(
    val host: String,
    val port: Int = 22,
    val username: String = "root",
    val password: String = "",
    val privateKey: String = "",
    val passphrase: String = "",
)

data class SshHostProfile(
    val id: String = UUID.randomUUID().toString(),
    val name: String,
    val host: String,
    val port: Int = 22,
    val username: String = "root",
    val authType: String = "password", // password | key | none
    val password: String = "",
    val privateKey: String = "",
    val passphrase: String = "",
    val jump: SshJumpHost? = null,
    val group: String? = null,
    val lastUsed: Long = System.currentTimeMillis(),
    val updatedAt: Long = System.currentTimeMillis(),
) {
    fun effectiveTs(): Long = maxOf(updatedAt, lastUsed)

    fun endpointKey(): String = "${username.trim().lowercase()}@${host.trim().lowercase()}:$port"

    fun toJson(includeCredentials: Boolean = false): JSONObject {
        val o = JSONObject()
            .put("id", id)
            .put("name", name)
            .put("host", host)
            .put("port", port)
            .put("username", username)
            .put("authType", authType)
            .put("group", group?.trim()?.ifEmpty { null } ?: JSONObject.NULL)
            .put("lastUsed", lastUsed)
            .put("updatedAt", updatedAt)
        jump?.let { j ->
            val jumpJson = JSONObject()
                .put("host", j.host)
                .put("port", j.port)
                .put("username", j.username)
            if (includeCredentials) {
                jumpJson
                    .put("password", j.password)
                    .put("privateKey", j.privateKey)
                    .put("passphrase", j.passphrase)
            }
            o.put("jump", jumpJson)
        }
        if (includeCredentials) {
            o.put("password", password)
                .put("privateKey", privateKey)
                .put("passphrase", passphrase)
        }
        return o
    }

    companion object {
        fun parse(o: JSONObject): SshHostProfile? {
            val host = o.optString("host", "").trim()
            if (host.isEmpty()) return null
            val id = o.optString("id", "").trim().ifEmpty { UUID.randomUUID().toString() }
            val user = o.optString("username", "root").trim().ifEmpty { "root" }
            val jumpObj = o.optJSONObject("jump")
            val jump = jumpObj?.let { j ->
                val jh = j.optString("host", "").trim()
                if (jh.isEmpty()) null
                else SshJumpHost(
                    host = jh,
                    port = j.optInt("port", 22).coerceIn(1, 65535),
                    username = j.optString("username", "root").trim().ifEmpty { "root" },
                    password = j.optString("password", ""),
                    privateKey = j.optString("privateKey", ""),
                    passphrase = j.optString("passphrase", ""),
                )
            }
            val groupRaw = if (o.isNull("group")) null else o.optString("group", "").trim().ifEmpty { null }
            val lastUsed = o.optLong("lastUsed", 0L)
            val updatedAt = o.optLong("updatedAt", lastUsed)
            return SshHostProfile(
                id = id,
                name = o.optString("name", "").trim().ifEmpty { "$user@$host" },
                host = host,
                port = o.optInt("port", 22).coerceIn(1, 65535),
                username = user,
                authType = o.optString("authType", "password").ifBlank { "password" },
                password = o.optString("password", ""),
                privateKey = o.optString("privateKey", ""),
                passphrase = o.optString("passphrase", ""),
                jump = jump,
                group = groupRaw,
                lastUsed = lastUsed,
                updatedAt = updatedAt,
            )
        }
    }
}

data class SshProbeSnapshot(
    val cpuPct: Float,
    val memUsedMb: Long,
    val memTotalMb: Long,
    val load1: Float,
    val diskPct: Int,
    val uptime: String,
    val hostname: String,
)

data class SftpFileEntry(
    val name: String,
    val path: String,
    val isDir: Boolean,
    val size: Long,
)

/** 纯 Kotlin 识别 Tailscale / 局域网 / 公网，零 JNI 开销 */
fun classifySshNetwork(host: String): String {
    val h = host.trim().removePrefix("[").removeSuffix("]").lowercase()
    if (h.isEmpty()) return "public"
    if (h.endsWith(".ts.net") || h.contains(".ts.net.")) return "tailscale"
    if (h == "localhost" || h.endsWith(".local") || h.endsWith(".lan") || h.endsWith(".home.arpa")) return "lan"
    val ipv4 = Regex("""^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$""").matchEntire(h)
    if (ipv4 != null) {
        val a = ipv4.groupValues[1].toIntOrNull() ?: return "public"
        val b = ipv4.groupValues[2].toIntOrNull() ?: return "public"
        return when {
            a == 100 && b in 64..127 -> "tailscale"
            a == 10 || a == 127 || (a == 192 && b == 168) || (a == 172 && b in 16..31) || (a == 169 && b == 254) -> "lan"
            else -> "public"
        }
    }
    if (h.startsWith("fd7a:115c:a1e0:")) return "tailscale"
    if (h == "::1" || h.startsWith("fc") || h.startsWith("fd") || h.startsWith("fe80:")) return "lan"
    return "public"
}

/** 解析 `root@100.88.1.2:2222` / `ubuntu@box.ts.net` / `192.168.1.10` */
fun parseQuickSshTarget(raw: String): Triple<String, String, Int>? {
    val s = raw.trim().removePrefix("ssh ").trim()
    if (s.isEmpty()) return null
    val at = s.lastIndexOf('@')
    val user = if (at > 0) s.substring(0, at).trim().ifEmpty { "root" } else "root"
    val rest = if (at > 0) s.substring(at + 1).trim() else s
    var host = rest
    var port = 22
    if (rest.startsWith("[")) {
        val close = rest.indexOf(']')
        if (close > 0) {
            host = rest.substring(1, close)
            val after = rest.substring(close + 1)
            if (after.startsWith(":")) {
                after.substring(1).toIntOrNull()?.takeIf { it in 1..65535 }?.let { port = it }
            }
        }
    } else if (rest.count { it == ':' } == 1) {
        val parts = rest.split(':')
        val p = parts[1].toIntOrNull()
        if (parts[0].isNotBlank() && p != null && p in 1..65535) {
            host = parts[0].trim()
            port = p
        }
    }
    if (host.isBlank()) return null
    return Triple(user, host, port)
}

class SshTabState(
    val id: String,
    val profile: SshHostProfile,
) {
    var sid by mutableStateOf(0L)
    var title by mutableStateOf(profile.name.ifBlank { "${profile.username}@${profile.host}" })
    var network by mutableStateOf(classifySshNetwork(profile.host))
    var status by mutableStateOf("connecting")
    var error by mutableStateOf<String?>(null)
    var fingerprint by mutableStateOf("")
    var probe by mutableStateOf<SshProbeSnapshot?>(null)
    var cwd by mutableStateOf("~")
    var fontSizeSp by mutableIntStateOf(12)
    var directInput by mutableStateOf(false)
    var unread by mutableStateOf(false)
    var vt by mutableStateOf(VtScreen(cols = 72, rows = 24))
    var vtRev by mutableIntStateOf(0)
    val utf8 = Utf8StreamDecoder()
    val history = mutableStateListOf<String>()
    val dirCache = ConcurrentHashMap<String, List<RemoteDirEntry>>()
    var lastCols = 72
    var lastRows = 24
    var resizeJob: Job? = null
}

/**
 * Android 原生多标签 SSH 会话管理器（驱动 Rust `airhand-ssh` + `russh-sftp` JNI）。
 * 支持同时连接多台 Linux 主机（Tailscale / 局域网 / 公网 / JumpHost），挂起后全部后台保活运行。
 */
class SshTerminalManager(private val app: AirhandApp) {
    private val legacyPrefsName = "airhand_ssh_hosts_v1"
    private val accountScoped = app.account.enabled
    @Volatile private var accountId = app.account.state.value.userId.takeIf { app.account.state.value.loggedIn }
    private var prefs = app.getSharedPreferences(preferencesName(accountId), Context.MODE_PRIVATE)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val pollerRunning = AtomicBoolean(false)

    val hosts = mutableStateListOf<SshHostProfile>()
    private val deletedHosts = ConcurrentHashMap<String, Long>()
    @Volatile
    private var syncedSnapshotHosts: List<SshHostProfile> = emptyList()
    val tabs = mutableStateListOf<SshTabState>()
    var activeTabId by mutableStateOf<String?>(null)
    var workspaceOpen by mutableStateOf(false)
    var pendingCredentialProfile by mutableStateOf<SshHostProfile?>(null)

    val hasActiveTabs: Boolean get() = tabs.isNotEmpty()
    val hasUnread: Boolean get() = tabs.any { it.unread }

    init {
        if (accountScoped && accountId != null) migrateLegacyPreferences()
        loadHosts()
    }

    private fun preferencesName(userId: String?): String {
        if (!accountScoped) return legacyPrefsName
        val accountHash = MessageDigest.getInstance("SHA-256")
            .digest((userId ?: "signed-out").toByteArray(Charsets.UTF_8))
            .joinToString("") { "%02x".format(it) }
        return "$legacyPrefsName-$accountHash"
    }

    private fun migrateLegacyPreferences() {
        val marker = java.io.File(app.filesDir, "ssh-account-migration-v1")
        if (marker.exists()) return
        val legacy = app.getSharedPreferences(legacyPrefsName, Context.MODE_PRIVATE)
        val values = legacy.all
        if (values.isNotEmpty()) {
            val editor = prefs.edit()
            for ((key, value) in values) {
                when (value) {
                    is String -> editor.putString(key, value)
                    is Boolean -> editor.putBoolean(key, value)
                    is Int -> editor.putInt(key, value)
                    is Long -> editor.putLong(key, value)
                    is Float -> editor.putFloat(key, value)
                    is Set<*> -> editor.putStringSet(key, value.filterIsInstance<String>().toSet())
                }
            }
            editor.commit()
        }
        marker.writeText("done")
    }

    /** Load this account's SSH profile store and encrypted credentials. */
    @Synchronized
    fun switchAccount(userId: String?) {
        if (!accountScoped || userId == accountId) return
        closeAll()
        pendingCredentialProfile = null
        hosts.clear()
        deletedHosts.clear()
        syncedSnapshotHosts = emptyList()
        accountId = userId
        prefs = app.getSharedPreferences(preferencesName(userId), Context.MODE_PRIVATE)
        if (userId != null) migrateLegacyPreferences()
        loadHosts()
    }

    private fun hostFingerprintKey(host: String, port: Int): String =
        "host_key_${host.trim().removePrefix("[").removeSuffix("]").lowercase()}:$port"

    fun openWorkspace() {
        workspaceOpen = true
        activeTabId?.let { id -> tabs.firstOrNull { it.id == id }?.unread = false }
    }

    fun suspendWorkspace() {
        workspaceOpen = false
    }

    fun selectTab(tabId: String?) {
        activeTabId = tabId
        if (tabId != null) {
            tabs.firstOrNull { it.id == tabId }?.unread = false
        }
    }

    fun saveHost(profile: SshHostProfile, notifySync: Boolean = true): SshHostProfile {
        val now = System.currentTimeMillis()
        val clean = profile.copy(
            name = profile.name.trim().ifBlank { "${profile.username.trim().ifBlank { "root" }}@${profile.host.trim()}" },
            host = profile.host.trim(),
            port = profile.port.coerceIn(1, 65535),
            username = profile.username.trim().ifBlank { "root" },
            group = profile.group?.trim()?.ifEmpty { null },
            lastUsed = now,
            updatedAt = now,
        )
        val previous = hosts.firstOrNull { it.id == clean.id }
        deletedHosts.remove(clean.id)
        hosts.removeAll { it.id == clean.id }
        hosts.add(0, clean)
        val persisted = persistHosts(hosts.toList())
        if (persisted && previous != null && previous.endpointKey() != clean.endpointKey()) {
            SshCredentialVault.delete(prefs, previous)
        }
        if (persisted && notifySync) app.scheduleWebDavAutoSync(delayMs = 1200L)
        return clean
    }

    fun setHostGroup(id: String, group: String?) {
        val cur = hosts.firstOrNull { it.id == id } ?: return
        saveHost(cur.copy(group = group?.trim()?.ifEmpty { null }))
    }

    fun renameHostGroup(oldGroup: String, newGroup: String?) {
        val src = oldGroup.trim()
        if (src.isEmpty()) return
        val dst = newGroup?.trim()?.ifEmpty { null }
        val now = System.currentTimeMillis()
        var changed = false
        for (i in hosts.indices) {
            if ((hosts[i].group?.trim() ?: "") == src) {
                hosts[i] = hosts[i].copy(group = dst, updatedAt = now)
                changed = true
            }
        }
        if (changed) {
            if (persistHosts(hosts.toList())) {
                app.scheduleWebDavAutoSync(delayMs = 1200L)
            }
        }
    }

    fun deleteHost(id: String) {
        hosts.firstOrNull { it.id == id }?.let { SshCredentialVault.delete(prefs, it) }
        hosts.removeAll { it.id == id }
        deletedHosts[id] = System.currentTimeMillis()
        if (persistHosts(hosts.toList())) {
            app.scheduleWebDavAutoSync(delayMs = 1200L)
        }
    }

    /** 供账号 / WebDAV 同步读取线程安全的 SSH 主机快照与删除墓碑 */
    fun snapshotForSync(): Pair<List<SshHostProfile>, Map<String, Long>> =
        syncedSnapshotHosts to HashMap(deletedHosts)

    /** 供账号 / WebDAV 同步写回合并后的 SSH 主机（不触发自动同步回环） */
    @Synchronized
    fun replaceFromSync(merged: List<SshHostProfile>, mergedDeleted: Map<String, Long>) {
        val localHosts = syncedSnapshotHosts
        val withLocalCredentials = merged.map { remote ->
            val local = localHosts.firstOrNull {
                it.id == remote.id && it.endpointKey() == remote.endpointKey()
            } ?: localHosts.firstOrNull { it.endpointKey() == remote.endpointKey() }
            if (local != null && SshCredentialVault.hasCredentials(local)) {
                SshCredentialVault.copyCredentials(local, remote)
            } else {
                remote
            }
        }
        deletedHosts.clear()
        deletedHosts.putAll(mergedDeleted)
        withLocalCredentials.forEach { deletedHosts.remove(it.id) }
        check(persistHosts(withLocalCredentials)) { "SSH profile storage failed" }
        val written = syncedSnapshotHosts
        val owner = prefs
        localHosts.filter { local ->
            withLocalCredentials.none {
                it.id == local.id && it.endpointKey() == local.endpointKey()
            }
        }.forEach { SshCredentialVault.delete(prefs, it) }
        scope.launch(Dispatchers.Main) {
            synchronized(this@SshTerminalManager) {
                if (prefs !== owner || syncedSnapshotHosts !== written) return@synchronized
                hosts.clear()
                hosts.addAll(written)
            }
        }
    }

    fun openTab(profile: SshHostProfile) {
        if (SshCredentialVault.requiresCredentials(profile)) {
            pendingCredentialProfile = profile
            workspaceOpen = true
            return
        }
        val saved = if (hosts.any { it.id == profile.id }) saveHost(profile) else profile
        val tab = SshTabState(id = "ssh-${UUID.randomUUID().toString().take(8)}", profile = saved)
        tabs.add(tab)
        activeTabId = tab.id
        workspaceOpen = true
        connectTab(tab)
    }

    fun requestPower(profile: SshHostProfile, action: String, onResult: (String) -> Unit) {
        requestPower(profile, action, null, onResult)
    }

    fun requestPower(tab: SshTabState, action: String, onResult: (String) -> Unit) {
        requestPower(tab.profile, action, tab.id, onResult)
    }

    private fun requestPower(profile: SshHostProfile, action: String, preferredTabId: String?, onResult: (String) -> Unit) {
        require(action == "reboot" || action == "poweroff")
        scope.launch {
            val existing = tabs.firstOrNull { it.id == preferredTabId && it.status == "open" }
                ?: tabs.firstOrNull {
                    val p = it.profile
                    p.id == profile.id && p.host.equals(profile.host, ignoreCase = true) && p.port == profile.port &&
                        p.username == profile.username && p.authType == profile.authType && p.jump == profile.jump && it.status == "open"
                }
            val tab = existing ?: SshTabState(id = "ssh-${UUID.randomUUID().toString().take(8)}", profile = profile)
            if (existing == null) {
                tabs.add(tab)
                activeTabId = tab.id
                workspaceOpen = true
                connectTab(tab)
                var remaining = 300
                while (tab.status == "connecting" && remaining-- > 0) delay(100L)
            }
            val ready = tab
            if (ready.status != "open" || ready.sid == 0L) {
                onResult("SSH 未连接：${ready.error ?: "连接失败或主机密钥校验未完成"}")
                return@launch
            }
            val nativeAction = if (action == "reboot") "restart" else "shutdown"
            val reply = withContext(Dispatchers.IO) {
                runCatching { Native.sshPower(ready.sid, nativeAction) }.getOrElse {
                    JSONObject().put("ok", false).put("error", it.message ?: "SSH 请求失败").toString()
                }
            }
            val parsed = runCatching { JSONObject(reply) }.getOrNull()
            onResult(if (parsed?.optBoolean("ok") == true) "已收到远程确认：${if (action == "reboot") "重启" else "关机"} 请求已执行。" else "远程操作未确认：${parsed?.optString("error")?.takeIf { it.isNotBlank() } ?: "连接中断或返回结果不明确"}")
        }
    }

    fun reconnectTab(tab: SshTabState) {
        val oldSid = tab.sid
        if (oldSid != 0L) {
            scope.launch(Dispatchers.IO) { runCatching { Native.sshClose(oldSid) } }
        }
        tab.sid = 0L
        tab.status = "connecting"
        tab.error = null
        tab.probe = null
        tab.vt = VtScreen(cols = tab.lastCols, rows = tab.lastRows)
        tab.utf8.reset()
        tab.vtRev++
        connectTab(tab)
    }

    fun closeTab(tabId: String) {
        val idx = tabs.indexOfFirst { it.id == tabId }
        if (idx < 0) return
        val tab = tabs.removeAt(idx)
        tab.resizeJob?.cancel()
        val sid = tab.sid
        if (sid != 0L) {
            scope.launch(Dispatchers.IO) { runCatching { Native.sshClose(sid) } }
        }
        if (activeTabId == tabId) {
            activeTabId = tabs.lastOrNull()?.id
        }
    }

    fun closeAll() {
        val copy = tabs.toList()
        tabs.clear()
        activeTabId = null
        workspaceOpen = false
        scope.launch(Dispatchers.IO) {
            copy.forEach { t ->
                if (t.sid != 0L) runCatching { Native.sshClose(t.sid) }
            }
        }
    }

    fun sendInput(tab: SshTabState, raw: String) {
        val sid = tab.sid
        if (sid == 0L || raw.isEmpty()) return
        val b64 = Base64.encodeToString(raw.toByteArray(Charsets.UTF_8), Base64.NO_WRAP)
        scope.launch(Dispatchers.IO) {
            runCatching { Native.sshInput(sid, b64) }
        }
    }

    fun clearTab(tab: SshTabState) {
        tab.vt.clear()
        tab.vtRev++
        if (tab.status == "open") sendInput(tab, "\u000C")
    }

    fun updateSize(tab: SshTabState, cols: Int, rows: Int) {
        val tc = cols.coerceIn(32, 200)
        val tr = rows.coerceIn(8, 80)
        if (tc == tab.lastCols && tr == tab.lastRows) return
        tab.lastCols = tc
        tab.lastRows = tr
        tab.vt.resize(tc, tr)
        tab.vtRev++
        val sid = tab.sid
        if (sid == 0L || tab.status != "open") return
        tab.resizeJob?.cancel()
        tab.resizeJob = scope.launch {
            delay(120L)
            withContext(Dispatchers.IO) {
                runCatching { Native.sshResize(sid, tc, tr) }
            }
        }
    }

    fun recordHistory(tab: SshTabState, cmd: String) {
        val trimmed = cmd.trim()
        if (trimmed.isEmpty()) return
        tab.history.remove(trimmed)
        tab.history.add(0, trimmed)
        if (tab.history.size > 150) tab.history.removeAt(tab.history.lastIndex)
        val nextCwd = predictCwdAfterCommand(tab.cwd, trimmed, isWindows = false)
        if (nextCwd != tab.cwd) {
            tab.cwd = nextCwd
            tab.dirCache.clear()
        }
    }

    suspend fun sftpList(tab: SshTabState, path: String): Result<Pair<String, List<SftpFileEntry>>> = withContext(Dispatchers.IO) {
        val sid = tab.sid
        if (sid == 0L) return@withContext Result.failure(IllegalStateException("SSH not connected"))
        runCatching {
            val req = JSONObject().put("op", "list").put("path", path)
            val resp = JSONObject(Native.sshSftp(sid, req.toString()))
            if (resp.optString("kind") != "listing") {
                throw IllegalStateException(resp.optString("message", "sftp list failed"))
            }
            val cwd = resp.optString("cwd", path)
            val arr = resp.optJSONArray("entries")
            val out = ArrayList<SftpFileEntry>(arr?.length() ?: 0)
            if (arr != null) {
                for (i in 0 until arr.length()) {
                    val o = arr.optJSONObject(i) ?: continue
                    out.add(
                        SftpFileEntry(
                            name = o.optString("name"),
                            path = o.optString("path"),
                            isDir = o.optBoolean("isDir"),
                            size = o.optLong("size", 0L),
                        ),
                    )
                }
            }
            cwd to out
        }
    }

    suspend fun sftpListEntriesCached(tab: SshTabState, dirPath: String): List<RemoteDirEntry> {
        tab.dirCache[dirPath]?.let { return it }
        val res = sftpList(tab, dirPath)
        val entries = res.getOrNull()?.second?.map { RemoteDirEntry(it.name, it.isDir) }.orEmpty()
        if (entries.isNotEmpty()) tab.dirCache[dirPath] = entries
        return entries
    }

    suspend fun sftpDownloadAll(tab: SshTabState, remotePath: String): Result<ByteArray> = withContext(Dispatchers.IO) {
        val sid = tab.sid
        if (sid == 0L) return@withContext Result.failure(IllegalStateException("SSH not connected"))
        runCatching {
            val out = ByteArrayOutputStream()
            var offset = 0L
            while (true) {
                val req = JSONObject()
                    .put("op", "read")
                    .put("path", remotePath)
                    .put("offset", offset)
                    .put("len", 192 * 1024)
                val resp = JSONObject(Native.sshSftp(sid, req.toString()))
                if (resp.optString("kind") != "data") {
                    throw IllegalStateException(resp.optString("message", "sftp read failed"))
                }
                val chunk = Base64.decode(resp.optString("data", ""), Base64.DEFAULT)
                if (chunk.isNotEmpty()) {
                    out.write(chunk)
                    offset += chunk.size
                }
                if (resp.optBoolean("eof") || chunk.isEmpty()) break
            }
            out.toByteArray()
        }
    }

    suspend fun sftpUploadAll(tab: SshTabState, remotePath: String, bytes: ByteArray): Result<Unit> = withContext(Dispatchers.IO) {
        val sid = tab.sid
        if (sid == 0L) return@withContext Result.failure(IllegalStateException("SSH not connected"))
        runCatching {
            if (bytes.isEmpty()) {
                val req = JSONObject()
                    .put("op", "write")
                    .put("path", remotePath)
                    .put("offset", 0L)
                    .put("data", "")
                    .put("truncate", true)
                val resp = JSONObject(Native.sshSftp(sid, req.toString()))
                if (resp.optString("kind") == "err") throw IllegalStateException(resp.optString("message"))
                return@runCatching
            }
            var offset = 0
            val chunkSize = 192 * 1024
            while (offset < bytes.size) {
                val end = (offset + chunkSize).coerceAtMost(bytes.size)
                val slice = bytes.copyOfRange(offset, end)
                val req = JSONObject()
                    .put("op", "write")
                    .put("path", remotePath)
                    .put("offset", offset.toLong())
                    .put("data", Base64.encodeToString(slice, Base64.NO_WRAP))
                    .put("truncate", offset == 0)
                val resp = JSONObject(Native.sshSftp(sid, req.toString()))
                if (resp.optString("kind") == "err") throw IllegalStateException(resp.optString("message"))
                offset = end
            }
        }
    }

    private fun connectTab(tab: SshTabState) {
        ensurePoller()
        val p = tab.profile
        scope.launch {
            val sid = withContext(Dispatchers.IO) {
                val cfg = JSONObject()
                    .put("host", p.host)
                    .put("port", p.port)
                    .put("username", p.username)
                    .put("cols", tab.lastCols)
                    .put("rows", tab.lastRows)
                    .put("term", "xterm-256color")
                    .put("keepaliveSecs", 15)
                    .put("enableProbe", true)
                hostFingerprintKey(p.host, p.port).let { pinKey ->
                    prefs.getString(pinKey, null)?.takeIf(String::isNotBlank)?.let { cfg.put("expectedFingerprint", it) }
                }
                if (p.authType == "password" && p.password.isNotEmpty()) cfg.put("password", p.password)
                if (p.authType == "key" && p.privateKey.isNotBlank()) {
                    cfg.put("privateKey", p.privateKey)
                    if (p.passphrase.isNotEmpty()) cfg.put("passphrase", p.passphrase)
                }
                p.jump?.let { j ->
                    val jo = JSONObject()
                        .put("host", j.host)
                        .put("port", j.port)
                        .put("username", j.username)
                    if (j.password.isNotEmpty()) jo.put("password", j.password)
                    if (j.privateKey.isNotBlank()) jo.put("privateKey", j.privateKey)
                    if (j.passphrase.isNotEmpty()) jo.put("passphrase", j.passphrase)
                    cfg.put("jump", jo)
                }
                runCatching { Native.sshConnect(cfg.toString()) }.getOrElse { e ->
                    withContext(Dispatchers.Main) {
                        tab.status = "error"
                        tab.error = e.message ?: "ssh connect failed"
                        tab.vt.feed("\r\n\u001B[31m[SSH Error: ${tab.error}]\u001B[0m\r\n")
                        tab.vtRev++
                    }
                    0L
                }
            }
            if (sid != 0L) {
                tab.sid = sid
            }
        }
    }

    private fun ensurePoller() {
        if (!pollerRunning.compareAndSet(false, true)) return
        thread(name = "airhand-ssh-poll", isDaemon = true) {
            while (true) {
                val raw = runCatching { Native.sshPollEvent(250) }.getOrNull()
                if (raw == null) {
                    if (tabs.isEmpty()) {
                        pollerRunning.set(false)
                        if (tabs.isNotEmpty() && pollerRunning.compareAndSet(false, true)) continue
                        break
                    }
                    continue
                }
                val ev = runCatching { JSONObject(raw) }.getOrNull() ?: continue
                scope.launch { handleSshEvent(ev) }
            }
        }
    }

    private fun handleSshEvent(ev: JSONObject) {
        val sid = ev.optLong("sid", 0L)
        val tab = tabs.firstOrNull { it.sid == sid } ?: return
        when (ev.optString("kind")) {
            "connected" -> {
                tab.status = "open"
                tab.error = null
                tab.fingerprint = ev.optString("fingerprint", "")
                if (tab.fingerprint.isNotBlank()) {
                    val key = hostFingerprintKey(tab.profile.host, tab.profile.port)
                    if (prefs.getString(key, null).isNullOrBlank()) prefs.edit().putString(key, tab.fingerprint).apply()
                }
                tab.network = ev.optString("network", tab.network)
            }
            "output" -> {
                if (tab.status == "connecting") tab.status = "open"
                val b64 = ev.optString("data", "")
                if (b64.isNotEmpty()) {
                    val decoded = tab.utf8.decode(Base64.decode(b64, Base64.DEFAULT))
                    if (decoded.isNotEmpty()) {
                        val prevAlt = tab.vt.inAltScreen
                        tab.vt.feed(decoded)
                        if (!prevAlt && tab.vt.inAltScreen) tab.directInput = true
                        else if (prevAlt && !tab.vt.inAltScreen) tab.directInput = false
                        tab.vtRev++
                        if (!workspaceOpen || activeTabId != tab.id) tab.unread = true
                    }
                }
            }
            "probe" -> {
                tab.probe = SshProbeSnapshot(
                    cpuPct = ev.optDouble("cpuPct", 0.0).toFloat(),
                    memUsedMb = ev.optLong("memUsedMb", 0L),
                    memTotalMb = ev.optLong("memTotalMb", 0L),
                    load1 = ev.optDouble("load1", 0.0).toFloat(),
                    diskPct = ev.optInt("diskPct", 0),
                    uptime = ev.optString("uptime", ""),
                    hostname = ev.optString("hostname", ""),
                )
            }
            "exited" -> {
                tab.status = "exited"
                tab.vt.feed("\r\n\u001B[90m[SSH exited]\u001B[0m\r\n")
                tab.vtRev++
            }
            "error" -> {
                tab.status = "error"
                tab.error = ev.optString("message", "error")
                tab.vt.feed("\r\n\u001B[31m[SSH Error: ${tab.error}]\u001B[0m\r\n")
                tab.vtRev++
            }
        }
    }

    private fun loadHosts() {
        prefs.getString("deleted_hosts", null)?.let { rawDel ->
            runCatching {
                val o = JSONObject(rawDel)
                val ks = o.keys()
                while (ks.hasNext()) {
                    val k = ks.next()
                    deletedHosts[k] = o.optLong(k, 0L)
                }
            }
        }
        val raw = prefs.getString("hosts", null) ?: return
        runCatching {
            val arr = JSONArray(raw)
            val parsed = ArrayList<SshHostProfile>()
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                SshHostProfile.parse(o)?.let { parsed.add(it) }
            }
            var migrationSucceeded = true
            val hydrated = parsed.map { profile ->
                if (SshCredentialVault.hasCredentials(profile) && !SshCredentialVault.store(prefs, profile)) {
                    migrationSucceeded = false
                    profile
                } else {
                    SshCredentialVault.hydrate(prefs, SshCredentialVault.withoutCredentials(profile))
                }
            }
            hosts.clear()
            hosts.addAll(hydrated)
            syncedSnapshotHosts = hydrated.toList()
            if (migrationSucceeded && parsed.any { SshCredentialVault.hasCredentials(it) }) {
                persistHosts(hydrated)
            }
        }
    }

    private fun persistHosts(list: List<SshHostProfile> = hosts.toList()): Boolean {
        val clean = list.sortedByDescending { it.effectiveTs() }.take(100)
        if (!clean.all { SshCredentialVault.store(prefs, it) }) return false
        val arr = JSONArray()
        for (h in clean) arr.put(h.toJson())
        val delObj = JSONObject()
        deletedHosts.entries.sortedByDescending { it.value }.take(200).forEach { (k, v) -> delObj.put(k, v) }
        val saved = prefs.edit()
            .putString("hosts", arr.toString())
            .putString("deleted_hosts", delObj.toString())
            .commit()
        if (saved) syncedSnapshotHosts = clean
        return saved
    }
}

fun sshNetColors(net: String, isDark: Boolean): Triple<String, Color, Color> = when (net) {
    "tailscale" -> if (isDark) {
        Triple("Tailscale", Color(0xFF3B0764), Color(0xFFD8B4FE))
    } else {
        Triple("Tailscale", Color(0xFFF3E8FF), Color(0xFF7E22CE))
    }
    "lan" -> if (isDark) {
        Triple("局域网", Color(0xFF14532D), Color(0xFF86EFAC))
    } else {
        Triple("局域网", Color(0xFFDCFCE7), Color(0xFF15803D))
    }
    else -> if (isDark) {
        Triple("公网", Color(0xFF1E3A5F), Color(0xFF93C5FD))
    } else {
        Triple("公网", Color(0xFFDBEAFE), Color(0xFF1D4ED8))
    }
}

/**
 * 嵌入「连接」主卡片的第三分段（与「连接码」「直连」并列）：
 * 支持快速连接 Linux SSH、一键扫描 Tailscale / 局域网 SSH 服务器并免密或凭据直连。
 */
@Composable
fun SshConnectTabPanel(mgr: SshTerminalManager) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val isDark = LocalAirhandDark.current

    var quickTarget by remember { mutableStateOf("") }
    var quickAuth by remember { mutableStateOf("password") }
    var quickPassword by remember { mutableStateOf("") }
    var quickKey by remember { mutableStateOf("") }
    var scanning by remember { mutableStateOf(false) }
    var scanned by remember { mutableStateOf(false) }
    var peers by remember { mutableStateOf<List<DiscoveredSshPeer>>(emptyList()) }
    var editingHost by remember { mutableStateOf<SshHostProfile?>(null) }
    var editorOpen by remember { mutableStateOf(false) }

    LaunchedEffect(mgr.pendingCredentialProfile) {
        mgr.pendingCredentialProfile?.let { profile ->
            editingHost = profile
            editorOpen = true
            mgr.pendingCredentialProfile = null
        }
    }

    fun triggerScan() {
        if (scanning) return
        scanning = true
        scanned = false
        scope.launch {
            peers = discoverAndroidSshPeers(app, quickTarget)
            scanned = true
            scanning = false
        }
    }

    fun connectQuick() {
        val parsed = parseQuickSshTarget(quickTarget)
        if (parsed == null) {
            Toast.makeText(ctx, "请输入有效地址，如 root@100.88.1.2", Toast.LENGTH_SHORT).show()
            return
        }
        val saved = mgr.saveHost(
            SshHostProfile(
                name = "${parsed.first}@${parsed.second}",
                host = parsed.second,
                port = parsed.third,
                username = parsed.first,
                authType = quickAuth,
                password = if (quickAuth == "password") quickPassword else "",
                privateKey = if (quickAuth == "key") quickKey else "",
            ),
        )
        quickTarget = ""
        quickPassword = ""
        mgr.openTab(saved)
    }

    fun oneClickPeer(peer: DiscoveredSshPeer) {
        val existing = mgr.hosts.firstOrNull { it.host.equals(peer.host, ignoreCase = true) && it.port == peer.port }
        if (existing != null) {
            mgr.openTab(existing)
            return
        }
        val lower = peer.hostname.lowercase()
        val inferredUser = when {
            lower.contains("azure") -> "azureuser"
            lower.contains("ubuntu") -> "ubuntu"
            lower.contains("debian") -> "debian"
            lower.contains("ec2") || lower.contains("aws") -> "ec2-user"
            else -> "root"
        }
        if (peer.tailscaleSsh) {
            val saved = mgr.saveHost(
                SshHostProfile(
                    name = peer.hostname.ifBlank { peer.host },
                    host = peer.host,
                    port = peer.port,
                    username = inferredUser,
                    authType = "none",
                ),
            )
            mgr.openTab(saved)
            return
        }
        editingHost = SshHostProfile(
            name = peer.hostname.ifBlank { peer.host },
            host = peer.host,
            port = peer.port,
            username = inferredUser,
            authType = if (peer.network == "tailscale") "none" else "password",
        )
        editorOpen = true
    }

    val softFieldColors = OutlinedTextFieldDefaults.colors(
        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
        focusedContainerColor = MaterialTheme.colorScheme.surfaceContainer,
        unfocusedBorderColor = Color.Transparent,
        focusedBorderColor = MaterialTheme.colorScheme.primary.copy(alpha = 0.55f),
    )

    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        OutlinedTextField(
            value = quickTarget,
            onValueChange = { quickTarget = it },
            singleLine = true,
            label = { Text("SSH 目标", maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis) },
            placeholder = {
                Text(
                    "root@100.88.1.2 / box.ts.net",
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            textStyle = TextStyle(fontFamily = Mono, fontSize = 13.5.sp),
            shape = RoundedCornerShape(16.dp),
            colors = softFieldColors,
            modifier = Modifier.fillMaxWidth(),
        )

        // 柔和浮动胶囊式认证选择器
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(Modifier.fillMaxWidth().padding(4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                listOf("password" to "密码", "none" to "Tailscale 免密", "key" to "私钥").forEach { (k, label) ->
                    val sel = quickAuth == k
                    Surface(
                        onClick = { quickAuth = k },
                        shape = RoundedCornerShape(12.dp),
                        color = if (sel) MaterialTheme.colorScheme.surfaceContainer else Color.Transparent,
                        shadowElevation = if (sel) 1.dp else 0.dp,
                        modifier = Modifier.weight(1f),
                    ) {
                        Box(Modifier.padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
                            Text(
                                label,
                                fontSize = 12.sp,
                                fontWeight = if (sel) FontWeight.SemiBold else FontWeight.Medium,
                                color = if (sel) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                    }
                }
            }
        }

        if (quickAuth == "password") {
            OutlinedTextField(
                value = quickPassword,
                onValueChange = { quickPassword = it },
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                label = { Text("SSH 密码", maxLines = 1, softWrap = false) },
                placeholder = { Text("输入登录密码", maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis) },
                shape = RoundedCornerShape(16.dp),
                colors = softFieldColors,
                modifier = Modifier.fillMaxWidth(),
            )
        } else if (quickAuth == "key") {
            OutlinedTextField(
                value = quickKey,
                onValueChange = { quickKey = it },
                maxLines = 3,
                label = { Text("OpenSSH 私钥 PEM", maxLines = 1, softWrap = false) },
                placeholder = { Text("-----BEGIN OPENSSH PRIVATE KEY-----", maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis) },
                textStyle = TextStyle(fontFamily = Mono, fontSize = 11.5.sp),
                shape = RoundedCornerShape(16.dp),
                colors = softFieldColors,
                modifier = Modifier.fillMaxWidth(),
            )
        }

        // Tailscale / 局域网 SSH 扫描与一键连接区
        Surface(
            shape = RoundedCornerShape(18.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.72f),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(
                            "Tailscale / 局域网 SSH",
                            style = MaterialTheme.typography.labelLarge,
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 1,
                            softWrap = false,
                        )
                        if (peers.isNotEmpty()) {
                            Surface(
                                shape = CircleShape,
                                color = MaterialTheme.colorScheme.secondaryContainer,
                            ) {
                                Text(
                                    peers.size.toString(),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                                    modifier = Modifier.padding(horizontal = 7.dp, vertical = 1.dp),
                                )
                            }
                        }
                    }
                    Surface(
                        onClick = { if (!scanning) triggerScan() },
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.85f),
                    ) {
                        Row(
                            Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            if (scanning) {
                                CircularProgressIndicator(Modifier.size(13.dp), strokeWidth = 2.dp)
                                Text("扫描中", fontSize = 11.5.sp, maxLines = 1, softWrap = false)
                            } else {
                                Icon(Icons.Outlined.Refresh, null, Modifier.size(14.dp), tint = MaterialTheme.colorScheme.onSecondaryContainer)
                                Text(
                                    "扫描",
                                    fontSize = 11.5.sp,
                                    fontWeight = FontWeight.Medium,
                                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }
                    }
                }

                if (scanned && peers.isEmpty()) {
                    Text(
                        "未探测到开放 22 端口的已知节点，可在上方输入 Tailscale IP / *.ts.net 地址后扫描或直连。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else if (peers.isNotEmpty()) {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        peers.forEach { peer ->
                            val saved = mgr.hosts.firstOrNull { it.host.equals(peer.host, ignoreCase = true) && it.port == peer.port }
                            val (netLabel, netBg, netFg) = sshNetColors(peer.network, isDark)
                            Surface(
                                onClick = { oneClickPeer(peer) },
                                shape = RoundedCornerShape(14.dp),
                                color = MaterialTheme.colorScheme.surfaceContainer,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Box(
                                        Modifier
                                            .size(8.dp)
                                            .clip(CircleShape)
                                            .background(if (peer.sshOpen) Color(0xFF4CD3A5) else MaterialTheme.colorScheme.outline),
                                    )
                                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                        Row(
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(5.dp),
                                        ) {
                                            Text(
                                                peer.hostname,
                                                style = MaterialTheme.typography.bodyMedium,
                                                fontWeight = FontWeight.SemiBold,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                                modifier = Modifier.weight(1f, fill = false),
                                            )
                                            Surface(color = netBg, shape = CircleShape) {
                                                Text(
                                                    if (peer.tailscaleSsh) "TS 免密" else netLabel,
                                                    color = netFg,
                                                    fontSize = 9.5.sp,
                                                    fontWeight = FontWeight.SemiBold,
                                                    maxLines = 1,
                                                    softWrap = false,
                                                    modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                                                )
                                            }
                                            peer.rttMs?.let { rtt ->
                                                Text(
                                                    "${rtt}ms",
                                                    fontFamily = Mono,
                                                    fontSize = 10.sp,
                                                    maxLines = 1,
                                                    softWrap = false,
                                                    color = if (isDark) Color(0xFF4CD3A5) else Color(0xFF0E9F72),
                                                )
                                            }
                                        }
                                        Text(
                                            buildString {
                                                append("${peer.host}:${peer.port}")
                                                if (!peer.banner.isNullOrBlank()) append(" · ${peer.banner}")
                                                else if (!peer.sshOpen) append(" · 22 未开放")
                                            },
                                            fontFamily = Mono,
                                            fontSize = 11.sp,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                    Surface(
                                        shape = CircleShape,
                                        color = if (peer.sshOpen) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceContainerHigh,
                                    ) {
                                        Text(
                                            if (saved != null) "一键直连" else "连接",
                                            color = if (peer.sshOpen) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant,
                                            fontSize = 11.sp,
                                            fontWeight = FontWeight.SemiBold,
                                            modifier = Modifier.padding(horizontal = 11.dp, vertical = 5.dp),
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            FilledTonalButton(
                onClick = {
                    editingHost = null
                    editorOpen = true
                },
                shape = RoundedCornerShape(16.dp),
                modifier = Modifier.height(48.dp),
            ) {
                Icon(Icons.Outlined.Add, null, Modifier.size(17.dp))
                Spacer(Modifier.width(4.dp))
                Text("高级", maxLines = 1)
            }
            Button(
                onClick = { connectQuick() },
                enabled = quickTarget.trim().isNotEmpty(),
                shape = RoundedCornerShape(16.dp),
                modifier = Modifier.weight(1f).height(48.dp),
            ) {
                Icon(Icons.Outlined.Terminal, null, Modifier.size(18.dp))
                Spacer(Modifier.width(6.dp))
                Text("连接 SSH 终端", maxLines = 1)
            }
        }
    }

    if (editorOpen) {
        SshHostEditorDialog(
            initial = editingHost,
            onDismiss = { editorOpen = false },
            onSave = { profile, connectNow ->
                val saved = mgr.saveHost(profile)
                editorOpen = false
                if (connectNow) mgr.openTab(saved)
            },
        )
    }
}

/**
 * 嵌入「我的设备」列表中的 SSH / Linux 主机分组（同步全局浅色/深色主题，样式与 Airhand 设备行完全一致）。
 */
@Composable
fun SshDevicesSectionContent(
    mgr: SshTerminalManager,
    query: String,
    modifier: Modifier = Modifier,
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val isDark = LocalAirhandDark.current
    var editingHost by remember { mutableStateOf<SshHostProfile?>(null) }
    var editorOpen by remember { mutableStateOf(false) }
    var renamingGroup by remember { mutableStateOf<String?>(null) }
    var scanning by remember { mutableStateOf(false) }
    var discovered by remember { mutableStateOf<List<DiscoveredSshPeer>>(emptyList()) }
    val groupPrefs = remember { ctx.getSharedPreferences("airhand_ui_prefs", Context.MODE_PRIVATE) }
    val collapsedGroups = remember {
        mutableStateMapOf<String, Boolean>().apply {
            groupPrefs.getStringSet("collapsed_ssh_groups", emptySet()).orEmpty().forEach { put(it, true) }
        }
    }
    fun toggleGroup(key: String) {
        val next = !(collapsedGroups[key] ?: false)
        collapsedGroups[key] = next
        groupPrefs.edit().putStringSet("collapsed_ssh_groups", collapsedGroups.filterValues { it }.keys).apply()
    }
    val existingGroups = mgr.hosts.mapNotNull { it.group?.trim()?.takeIf { g -> g.isNotEmpty() } }.distinct().sorted()

    val q = query.trim()
    val filteredHosts = mgr.hosts.filter { h ->
        q.isEmpty() ||
            h.name.contains(q, ignoreCase = true) ||
            h.host.contains(q, ignoreCase = true) ||
            h.username.contains(q, ignoreCase = true) ||
            (h.group?.contains(q, ignoreCase = true) == true)
    }

    Column(modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 20.dp, end = 16.dp, top = 16.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    "SSH / Linux 服务器",
                    style = MaterialTheme.typography.titleSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (mgr.hosts.isNotEmpty()) {
                    Surface(
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.secondaryContainer,
                    ) {
                        Text(
                            mgr.hosts.size.toString(),
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSecondaryContainer,
                            modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                        )
                    }
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                TextButton(
                    onClick = {
                        if (scanning) return@TextButton
                        scanning = true
                        scope.launch {
                            discovered = discoverAndroidSshPeers(app)
                            scanning = false
                        }
                    },
                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                ) {
                    if (scanning) {
                        CircularProgressIndicator(Modifier.size(13.dp), strokeWidth = 2.dp)
                        Spacer(Modifier.width(4.dp))
                    } else {
                        Icon(Icons.Outlined.Refresh, null, Modifier.size(15.dp))
                        Spacer(Modifier.width(3.dp))
                    }
                    Text("扫描", fontSize = 12.sp)
                }
                TextButton(
                    onClick = {
                        editingHost = null
                        editorOpen = true
                    },
                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                ) {
                    Icon(Icons.Outlined.Add, null, Modifier.size(15.dp))
                    Spacer(Modifier.width(2.dp))
                    Text("添加", fontSize = 12.sp)
                }
            }
        }

        if (discovered.isNotEmpty()) {
            SettingsGroupCard(modifier = Modifier.padding(bottom = 8.dp)) {
                discovered.forEachIndexed { idx, peer ->
                    if (idx > 0) {
                        HorizontalDivider(
                            Modifier.padding(start = 52.dp, end = 16.dp),
                            thickness = 0.5.dp,
                            color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
                        )
                    }
                    val saved = mgr.hosts.firstOrNull { it.host.equals(peer.host, ignoreCase = true) && it.port == peer.port }
                    val (netLabel, netBg, netFg) = sshNetColors(peer.network, isDark)
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clickable {
                                if (saved != null) {
                                    mgr.openTab(saved)
                                } else {
                                    editingHost = SshHostProfile(
                                        name = peer.hostname.ifBlank { peer.host },
                                        host = peer.host,
                                        port = peer.port,
                                        username = "root",
                                        authType = if (peer.network == "tailscale") "none" else "password",
                                    )
                                    editorOpen = true
                                }
                            }
                            .padding(horizontal = 16.dp, vertical = 11.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Box(
                            Modifier
                                .size(10.dp)
                                .clip(CircleShape)
                                .background(if (peer.sshOpen) Color(0xFF22C55E) else MaterialTheme.colorScheme.outline),
                        )
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                Text(
                                    peer.hostname,
                                    style = MaterialTheme.typography.bodyMedium,
                                    fontWeight = FontWeight.SemiBold,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f, fill = false),
                                )
                                Surface(color = netBg, shape = RoundedCornerShape(5.dp)) {
                                    Text(
                                        if (peer.tailscaleSsh) "TS 免密" else netLabel,
                                        color = netFg,
                                        fontSize = 9.5.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        maxLines = 1,
                                        softWrap = false,
                                        modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                    )
                                }
                                peer.rttMs?.let {
                                    Text(
                                        "${it}ms",
                                        fontFamily = Mono,
                                        fontSize = 10.sp,
                                        maxLines = 1,
                                        softWrap = false,
                                        color = if (isDark) Color(0xFF4ADE80) else Color(0xFF15803D),
                                    )
                                }
                            }
                            Text(
                                "${peer.host}:${peer.port}" + (peer.banner?.let { " · $it" } ?: if (!peer.sshOpen) " · 22 未开放" else ""),
                                fontFamily = Mono,
                                fontSize = 11.sp,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Text(
                            if (saved != null) "一键直连" else "连接",
                            color = MaterialTheme.colorScheme.primary,
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.SemiBold,
                        )
                    }
                }
            }
        }

        if (filteredHosts.isEmpty()) {
            SettingsGroupCard {
                Text(
                    if (mgr.hosts.isEmpty()) {
                        "暂无保存的 SSH 服务器。可在上方「SSH 终端」分段快捷连接，或点右上角「扫描 / 添加」。"
                    } else {
                        "无匹配的 SSH 服务器"
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 18.dp, vertical = 14.dp),
                )
            }
        } else {
            val grouped = LinkedHashMap<String, MutableList<SshHostProfile>>()
            filteredHosts.forEach { h ->
                val g = h.group?.trim().orEmpty()
                grouped.getOrPut(g) { ArrayList() }.add(h)
            }
            val groupKeys = grouped.keys.sortedWith(compareBy<String> { it.isEmpty() }.thenBy { it.lowercase() })
            val hasNamedGroup = groupKeys.any { it.isNotEmpty() }
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                groupKeys.forEach { gKey ->
                    val list = grouped[gKey].orEmpty()
                    val colKey = gKey.ifEmpty { "__default__" }
                    val collapsed = collapsedGroups[colKey] == true
                    Column {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable { toggleGroup(colKey) }
                                .padding(start = 18.dp, end = 12.dp, top = 4.dp, bottom = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Icon(
                                    if (collapsed) Icons.Outlined.KeyboardArrowRight else Icons.Outlined.KeyboardArrowDown,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.size(18.dp),
                                )
                                Text(
                                    gKey.ifEmpty { if (hasNamedGroup) "未分组" else "全部主机" },
                                    style = MaterialTheme.typography.labelLarge,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                                Surface(
                                    shape = CircleShape,
                                    color = MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.7f),
                                ) {
                                    Text(
                                        list.size.toString(),
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSecondaryContainer,
                                        modifier = Modifier.padding(horizontal = 6.dp, vertical = 1.dp),
                                    )
                                }
                            }
                            if (gKey.isNotEmpty()) {
                                IconButton(
                                    onClick = { renamingGroup = gKey },
                                    modifier = Modifier.size(30.dp),
                                ) {
                                    Icon(
                                        Icons.Outlined.Edit,
                                        contentDescription = "编辑分组",
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.size(15.dp),
                                    )
                                }
                            }
                        }
                        if (!collapsed) {
                            SettingsGroupCard {
                                list.forEachIndexed { idx, h ->
                                    if (idx > 0) {
                                        HorizontalDivider(
                                            Modifier.padding(start = 66.dp, end = 16.dp),
                                            thickness = 0.5.dp,
                                            color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
                                        )
                                    }
                                    val (netLabel, netBg, netFg) = sshNetColors(classifySshNetwork(h.host), isDark)
                                    val activeCount = mgr.tabs.count { it.profile.id == h.id }
                                    Row(
                                        Modifier
                                            .fillMaxWidth()
                                            .clickable { mgr.openTab(h) }
                                            .padding(start = 16.dp, end = 6.dp, top = 11.dp, bottom = 11.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                                    ) {
                                        Surface(
                                            shape = RoundedCornerShape(12.dp),
                                            color = netBg,
                                            modifier = Modifier.size(38.dp),
                                        ) {
                                            Box(contentAlignment = Alignment.Center) {
                                                Icon(Icons.Outlined.Terminal, null, tint = netFg, modifier = Modifier.size(20.dp))
                                            }
                                        }
                                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                                            Row(
                                                Modifier.fillMaxWidth(),
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                            ) {
                                                Text(
                                                    h.name,
                                                    style = MaterialTheme.typography.bodyLarge,
                                                    fontWeight = FontWeight.Medium,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                    modifier = Modifier.weight(1f, fill = false),
                                                )
                                                Surface(color = netBg, shape = RoundedCornerShape(5.dp)) {
                                                    Text(
                                                        netLabel,
                                                        color = netFg,
                                                        fontSize = 9.5.sp,
                                                        fontWeight = FontWeight.SemiBold,
                                                        maxLines = 1,
                                                        softWrap = false,
                                                        modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                                    )
                                                }
                                                if (activeCount > 0) {
                                                    Surface(color = if (isDark) Color(0xFF14532D) else Color(0xFFDCFCE7), shape = RoundedCornerShape(5.dp)) {
                                                        Text(
                                                            "运行中($activeCount)",
                                                            color = if (isDark) Color(0xFF86EFAC) else Color(0xFF15803D),
                                                            fontSize = 9.5.sp,
                                                            fontWeight = FontWeight.SemiBold,
                                                            maxLines = 1,
                                                            softWrap = false,
                                                            modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                                        )
                                                    }
                                                }
                                            }
                                            Text(
                                                "${h.username}@${h.host}:${h.port}" + (h.jump?.let { " ⇢ via ${it.host}" } ?: ""),
                                                fontFamily = Mono,
                                                fontSize = 11.5.sp,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                        IconButton(
                                            onClick = {
                                                editingHost = h
                                                editorOpen = true
                                            },
                                            modifier = Modifier.size(36.dp),
                                        ) {
                                            Icon(Icons.Outlined.Edit, "编辑", tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(18.dp))
                                        }
                                        IconButton(
                                            onClick = { mgr.deleteHost(h.id) },
                                            modifier = Modifier.size(36.dp),
                                        ) {
                                            Icon(Icons.Outlined.DeleteOutline, "删除", tint = MaterialTheme.colorScheme.error, modifier = Modifier.size(18.dp))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    renamingGroup?.let { oldGroup ->
        var input by remember(oldGroup) { mutableStateOf(oldGroup) }
        AlertDialog(
            onDismissRequest = { renamingGroup = null },
            title = { Text("编辑 SSH 分组「$oldGroup」") },
            text = {
                OutlinedTextField(
                    value = input,
                    onValueChange = { input = it },
                    singleLine = true,
                    label = { Text("新的分组名称") },
                    placeholder = { Text("留空则解散分组") },
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    TextButton(
                        onClick = {
                            mgr.renameHostGroup(oldGroup, null)
                            renamingGroup = null
                        },
                    ) { Text("解散分组") }
                    Button(
                        onClick = {
                            mgr.renameHostGroup(oldGroup, input.trim().ifEmpty { null })
                            renamingGroup = null
                        },
                    ) { Text("保存") }
                }
            },
            dismissButton = { TextButton(onClick = { renamingGroup = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }

    if (editorOpen) {
        SshHostEditorDialog(
            initial = editingHost,
            existingGroups = existingGroups,
            onDismiss = { editorOpen = false },
            onSave = { profile, connectNow ->
                val saved = mgr.saveHost(profile)
                editorOpen = false
                if (connectNow) mgr.openTab(saved)
            },
        )
    }
}

/**
 * 全局 LumeTerm 风格 Android 多标签 SSH 工作台覆盖层：
 * 支持同时连接多台 Linux 主机（Tailscale/局域网/公网/JumpHost），含实时探针、SFTP、双输入、Fish+Fig 补全与一键挂起。
 */
@Composable
fun GlobalSshWorkspaceOverlay(mgr: SshTerminalManager) {
    if (!mgr.workspaceOpen) return

    val ctx = LocalContext.current
    val pal = rememberSshPalette()
    val keyboardController = LocalSoftwareKeyboardController.current
    var editingHost by remember { mutableStateOf<SshHostProfile?>(null) }
    var editorOpen by remember { mutableStateOf(false) }

    DisposableEffect(pal.isDark) {
        val window = ctx.findActivity()?.window
        val insetsCtrl = window?.let { WindowCompat.getInsetsController(it, it.decorView) }
        val prevLightStatus = insetsCtrl?.isAppearanceLightStatusBars
        val prevLightNav = insetsCtrl?.isAppearanceLightNavigationBars
        if (insetsCtrl != null) {
            insetsCtrl.isAppearanceLightStatusBars = !pal.isDark
            insetsCtrl.isAppearanceLightNavigationBars = !pal.isDark
        }
        onDispose {
            if (insetsCtrl != null && prevLightStatus != null && prevLightNav != null) {
                insetsCtrl.isAppearanceLightStatusBars = prevLightStatus
                insetsCtrl.isAppearanceLightNavigationBars = prevLightNav
            }
        }
    }

    BackHandler {
        if (editorOpen) {
            editorOpen = false
        } else {
            keyboardController?.hide()
            mgr.suspendWorkspace()
            if (mgr.hasActiveTabs) {
                Toast.makeText(ctx, "SSH 终端已挂起后台运行，点击浮窗可瞬时恢复", Toast.LENGTH_SHORT).show()
            }
        }
    }

    val activeTab = mgr.tabs.firstOrNull { it.id == mgr.activeTabId }

    Box(
        Modifier
            .fillMaxSize()
            .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {},
    ) {
        Surface(modifier = Modifier.fillMaxSize(), color = pal.bg, contentColor = pal.text) {
            Column(Modifier.fillMaxSize()) {
                // 顶部 LumeTerm 多标签栏（同步全局浅色/深色主题）
                Row(
                    Modifier
                        .fillMaxWidth()
                        .background(pal.bar)
                        .statusBarsPadding()
                        .padding(horizontal = 4.dp, vertical = 5.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(
                        onClick = {
                            keyboardController?.hide()
                            mgr.suspendWorkspace()
                            if (mgr.hasActiveTabs) {
                                Toast.makeText(ctx, "SSH 已挂起后台运行", Toast.LENGTH_SHORT).show()
                            }
                        },
                        modifier = Modifier.size(36.dp),
                    ) {
                        Icon(Icons.Outlined.KeyboardArrowDown, "挂起", tint = pal.accent, modifier = Modifier.size(22.dp))
                    }

                    Row(
                        Modifier
                            .weight(1f)
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Surface(
                            onClick = { mgr.selectTab(null) },
                            shape = RoundedCornerShape(8.dp),
                            color = if (activeTab == null) pal.accentBg else pal.card,
                            border = BorderStroke(1.dp, if (activeTab == null) pal.accent else pal.border),
                        ) {
                            Row(
                                Modifier.padding(horizontal = 9.dp, vertical = 5.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                Icon(Icons.Outlined.Add, null, tint = if (activeTab == null) pal.accentFg else pal.accent, modifier = Modifier.size(14.dp))
                                Text(
                                    "新建",
                                    color = if (activeTab == null) pal.accentFg else pal.text,
                                    fontSize = 11.5.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }

                        mgr.tabs.forEach { tab ->
                            val selected = tab.id == activeTab?.id
                            val dotColor = when (tab.status) {
                                "open" -> pal.good
                                "connecting" -> Color(0xFFF59E0B)
                                else -> pal.danger
                            }
                            Surface(
                                onClick = { mgr.selectTab(tab.id) },
                                shape = RoundedCornerShape(8.dp),
                                color = if (selected) pal.bg else pal.card,
                                border = BorderStroke(1.dp, if (selected) pal.accent else pal.border),
                            ) {
                                Row(
                                    Modifier.padding(start = 8.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                                ) {
                                    Box(Modifier.size(7.dp).clip(CircleShape).background(dotColor))
                                    Text(
                                        tab.title,
                                        color = pal.text,
                                        fontSize = 11.5.sp,
                                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                        maxLines = 1,
                                        softWrap = false,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    if (tab.unread && !selected) {
                                        Box(Modifier.size(6.dp).clip(CircleShape).background(Color(0xFF38BDF8)))
                                    }
                                    Icon(
                                        Icons.Outlined.Close,
                                        contentDescription = "关闭",
                                        tint = pal.muted,
                                        modifier = Modifier
                                            .size(16.dp)
                                            .clickable { mgr.closeTab(tab.id) },
                                    )
                                }
                            }
                        }
                    }
                }

                HorizontalDivider(color = pal.border, thickness = 1.dp)

                if (activeTab == null) {
                    SshHostsHomePane(
                        mgr = mgr,
                        pal = pal,
                        onAddHost = {
                            editingHost = null
                            editorOpen = true
                        },
                        onEditHost = { h ->
                            editingHost = h
                            editorOpen = true
                        },
                    )
                } else {
                    SshActiveTerminalPane(mgr = mgr, tab = activeTab, pal = pal)
                }
            }
        }
    }

    if (editorOpen) {
        SshHostEditorDialog(
            initial = editingHost,
            onDismiss = { editorOpen = false },
            onSave = { profile, connectNow ->
                val saved = mgr.saveHost(profile)
                editorOpen = false
                if (connectNow) mgr.openTab(saved)
            },
        )
    }
}

@Composable
private fun SshHostsHomePane(
    mgr: SshTerminalManager,
    pal: SshPalette,
    onAddHost: () -> Unit,
    onEditHost: (SshHostProfile) -> Unit,
) {
    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .navigationBarsPadding()
            .imePadding(),
        contentPadding = PaddingValues(14.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item {
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = pal.bar,
                border = BorderStroke(1.dp, pal.border),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Box(Modifier.padding(14.dp)) {
                    SshConnectTabPanel(mgr = mgr)
                }
            }
        }

        item {
            Text(
                "已保存 Linux / SSH 主机 (${mgr.hosts.size})",
                color = pal.muted,
                fontSize = 12.sp,
                fontWeight = FontWeight.SemiBold,
            )
        }

        if (mgr.hosts.isEmpty()) {
            item {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = pal.bar,
                    border = BorderStroke(1.dp, pal.border),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        "暂无保存的 SSH 主机。可在上方扫描 Tailscale / 局域网 SSH 节点一键连接，或手动输入 user@host[:port]。",
                        color = pal.muted,
                        fontSize = 12.5.sp,
                        modifier = Modifier.padding(16.dp),
                    )
                }
            }
        } else {
            items(mgr.hosts.toList(), key = { it.id }) { h ->
                var pendingPower by remember(h.id) { mutableStateOf<String?>(null) }
                var powerResult by remember(h.id) { mutableStateOf<String?>(null) }
                val (netLabel, netBg, netFg) = sshNetColors(classifySshNetwork(h.host), pal.isDark)
                Surface(
                    onClick = { mgr.openTab(h) },
                    shape = RoundedCornerShape(12.dp),
                    color = pal.bar,
                    border = BorderStroke(1.dp, pal.border),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                            Row(
                                Modifier.fillMaxWidth(),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Text(
                                    h.name,
                                    color = pal.text,
                                    fontWeight = FontWeight.SemiBold,
                                    fontSize = 13.5.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f, fill = false),
                                )
                                Surface(color = netBg, shape = RoundedCornerShape(5.dp)) {
                                    Text(
                                        netLabel,
                                        color = netFg,
                                        fontSize = 10.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        maxLines = 1,
                                        softWrap = false,
                                        modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                    )
                                }
                            }
                            Text(
                                "${h.username}@${h.host}:${h.port}" + (h.jump?.let { " ⇢ via ${it.host}" } ?: ""),
                                color = pal.muted,
                                fontFamily = Mono,
                                fontSize = 11.5.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        IconButton(onClick = { onEditHost(h) }, modifier = Modifier.size(34.dp)) {
                            Icon(Icons.Outlined.Edit, "编辑", tint = pal.muted, modifier = Modifier.size(17.dp))
                        }
                        IconButton(onClick = { mgr.deleteHost(h.id) }, modifier = Modifier.size(34.dp)) {
                            Icon(Icons.Outlined.DeleteOutline, "删除", tint = pal.danger, modifier = Modifier.size(17.dp))
                        }
                    }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                    TextButton(onClick = { pendingPower = "reboot" }) { Text("重启") }
                    TextButton(onClick = { pendingPower = "poweroff" }, colors = androidx.compose.material3.ButtonDefaults.textButtonColors(contentColor = pal.danger)) { Text("关机") }
                }
                pendingPower?.let { action ->
                    AlertDialog(
                        onDismissRequest = { pendingPower = null },
                        title = { Text("确认${if (action == "reboot") "重启" else "关机"}远程主机") },
                        text = { Text("主机：${h.name}（${h.username}@${h.host}:${h.port}）\n\n将通过此主机已保存的 SSH 凭据并完成主机密钥校验后发送远程${if (action == "reboot") "重启" else "关机"}请求。") },
                        confirmButton = { TextButton(onClick = { pendingPower = null; mgr.requestPower(h, action) { powerResult = it } }) { Text("确认${if (action == "reboot") "重启" else "关机"}") } },
                        dismissButton = { TextButton(onClick = { pendingPower = null }) { Text("取消") } },
                    )
                }
                powerResult?.let { message ->
                    AlertDialog(onDismissRequest = { powerResult = null }, title = { Text("远程操作结果") }, text = { Text(message) }, confirmButton = { TextButton(onClick = { powerResult = null }) { Text("知道了") } })
                }
            }
        }
    }
}

@Composable
private fun SshActiveTerminalPane(mgr: SshTerminalManager, tab: SshTabState, pal: SshPalette) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val keyboardController = LocalSoftwareKeyboardController.current
    val inputFocusRequester = remember { FocusRequester() }
    val directFocusRequester = remember { FocusRequester() }

    var inputVal by remember(tab.id) { mutableStateOf(TextFieldValue("")) }
    var inputFocused by remember(tab.id) { mutableStateOf(false) }
    var directFieldVal by remember(tab.id) { mutableStateOf(TextFieldValue(SSH_SENTINEL, TextRange(SSH_SENTINEL.length))) }
    var directFocused by remember(tab.id) { mutableStateOf(false) }
    var selectMode by remember(tab.id) { mutableStateOf(false) }
    var historyOpen by remember(tab.id) { mutableStateOf(false) }
    var sftpOpen by remember(tab.id) { mutableStateOf(false) }
    var pendingPower by remember(tab.id) { mutableStateOf<String?>(null) }
    var powerResult by remember(tab.id) { mutableStateOf<String?>(null) }
    var remoteEntries by remember(tab.id) { mutableStateOf<List<RemoteDirEntry>>(emptyList()) }

    val scrollState = rememberScrollState()
    val hScrollState = rememberScrollState()
    val showJumpBottom by remember {
        derivedStateOf { scrollState.maxValue > 80 && scrollState.value < scrollState.maxValue - 80 }
    }

    val vt = tab.vt
    val vtRev = tab.vtRev
    val liveAlt = remember(vt, vtRev) { vt.inAltScreen }
    val liveOut = remember(vt, vtRev, tab.directInput, pal.isDark) {
        vt.renderAnnotated(showCursor = tab.directInput || vt.inAltScreen, darkTheme = pal.isDark)
    }

    val pathQuery = remember(inputVal.text, tab.cwd) {
        extractRemotePathQuery(inputVal.text, if (tab.cwd == "~") "." else tab.cwd, isWindows = false)
    }
    LaunchedEffect(pathQuery?.dirPath, tab.status, tab.directInput) {
        val q = pathQuery
        if (q == null || tab.status != "open" || tab.directInput) {
            remoteEntries = emptyList()
            return@LaunchedEffect
        }
        delay(150L)
        remoteEntries = mgr.sftpListEntriesCached(tab, q.dirPath)
    }

    val suggestions = remember(inputVal.text, tab.history.toList(), pathQuery, remoteEntries) {
        computeTerminalSuggestions(
            input = inputVal.text,
            isWindows = false,
            history = tab.history.toList(),
            pathQuery = pathQuery,
            remoteEntries = remoteEntries,
            limit = 12,
        )
    }
    val inlineGhost = remember(inputVal.text, suggestions) { computeInlineGhost(inputVal.text, suggestions) }

    fun focusInput() {
        runCatching { inputFocusRequester.requestFocus() }
        keyboardController?.show()
    }

    fun focusDirect() {
        directFieldVal = TextFieldValue(SSH_SENTINEL, TextRange(SSH_SENTINEL.length))
        runCatching { directFocusRequester.requestFocus() }
        keyboardController?.show()
    }

    fun applySuggestion(s: TermSuggestion) {
        val pos = (s.cursorPos ?: s.insertText.length).coerceIn(0, s.insertText.length)
        inputVal = TextFieldValue(s.insertText, selection = TextRange(pos))
        focusInput()
    }

    fun submitCmd() {
        if (tab.status != "open") return
        val cmd = inputVal.text
        mgr.sendInput(tab, "$cmd\r")
        mgr.recordHistory(tab, cmd)
        inputVal = TextFieldValue("")
    }

    LaunchedEffect(vtRev, liveAlt) {
        if (liveAlt) scrollState.scrollTo(0)
        else if (!showJumpBottom) scrollState.scrollTo(scrollState.maxValue)
    }

    Column(Modifier.fillMaxSize()) {
        // LumeTerm 实时 Linux 系统探针 + 工具条
        Row(
            Modifier
                .fillMaxWidth()
                .background(pal.subBar)
                .padding(horizontal = 8.dp, vertical = 5.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            val probe = tab.probe
            if (probe != null) {
                Row(
                    Modifier
                        .weight(1f)
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        "CPU ${probe.cpuPct.toInt()}%",
                        color = if (probe.cpuPct > 80f) pal.danger else pal.good,
                        fontFamily = Mono,
                        fontSize = 10.5.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        "RAM ${"%.1f".format(probe.memUsedMb / 1024.0)}/${"%.1f".format(probe.memTotalMb / 1024.0)}G",
                        color = pal.accent,
                        fontFamily = Mono,
                        fontSize = 10.5.sp,
                    )
                    Text("Load ${"%.2f".format(probe.load1)}", color = if (pal.isDark) Color(0xFFFACC15) else Color(0xFFB45309), fontFamily = Mono, fontSize = 10.5.sp)
                    Text("Disk ${probe.diskPct}%", color = if (pal.isDark) Color(0xFFD8B4FE) else Color(0xFF7E22CE), fontFamily = Mono, fontSize = 10.5.sp)
                }
            } else {
                Text(
                    "${tab.profile.username}@${tab.profile.host}:${tab.profile.port}",
                    color = pal.muted,
                    fontFamily = Mono,
                    fontSize = 11.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
            }

            Surface(
                onClick = { sftpOpen = true },
                shape = RoundedCornerShape(6.dp),
                color = pal.accentBg,
                border = BorderStroke(1.dp, pal.accent.copy(alpha = 0.6f)),
            ) {
                Text("SFTP", color = pal.accentFg, fontSize = 10.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp))
            }

            Surface(
                onClick = { tab.fontSizeSp = if (tab.fontSizeSp >= 16) 10 else tab.fontSizeSp + 1 },
                shape = RoundedCornerShape(6.dp),
                color = pal.card,
                border = BorderStroke(1.dp, pal.border),
            ) {
                Text("${tab.fontSizeSp}px", color = pal.text, fontFamily = Mono, fontSize = 10.sp, modifier = Modifier.padding(horizontal = 5.dp, vertical = 2.dp))
            }

            if (!liveAlt) {
                Surface(
                    onClick = { selectMode = !selectMode },
                    shape = RoundedCornerShape(6.dp),
                    color = if (selectMode) pal.accentBg else pal.card,
                    border = BorderStroke(1.dp, if (selectMode) pal.accent else pal.border),
                ) {
                    Text(if (selectMode) "选字中" else "选字", color = if (selectMode) pal.accentFg else pal.muted, fontSize = 10.sp, modifier = Modifier.padding(horizontal = 5.dp, vertical = 2.dp))
                }
            }

            Surface(
                onClick = {
                    val next = !tab.directInput
                    tab.directInput = next
                    if (next) {
                        selectMode = false
                        focusDirect()
                    } else {
                        focusInput()
                    }
                },
                shape = RoundedCornerShape(6.dp),
                color = if (tab.directInput) pal.goodBg else pal.card,
                border = BorderStroke(1.dp, if (tab.directInput) pal.good else pal.border),
            ) {
                Text(
                    if (tab.directInput) "直输" else "命令栏",
                    color = if (tab.directInput) pal.goodFg else pal.accent,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                )
            }

            IconButton(
                onClick = {
                    val plain = liveOut.text
                    if (plain.isNotBlank()) {
                        app.clipboard.write(plain)
                        Toast.makeText(ctx, R.string.copied, Toast.LENGTH_SHORT).show()
                    }
                },
                modifier = Modifier.size(28.dp),
            ) {
                Icon(Icons.Outlined.ContentCopy, null, tint = pal.muted, modifier = Modifier.size(15.dp))
            }
            IconButton(onClick = { mgr.clearTab(tab) }, modifier = Modifier.size(28.dp)) {
                Icon(Icons.Outlined.DeleteOutline, null, tint = pal.muted, modifier = Modifier.size(15.dp))
            }
            IconButton(onClick = { mgr.reconnectTab(tab) }, modifier = Modifier.size(28.dp)) {
                Icon(Icons.Outlined.Refresh, null, tint = pal.text, modifier = Modifier.size(15.dp))
            }
        }

        HorizontalDivider(color = pal.border, thickness = 1.dp)

        // 终端主输出视口
        BoxWithConstraints(
            Modifier
                .weight(1f)
                .fillMaxWidth()
                .background(pal.bg),
        ) {
            val visCols = ((maxWidth.value - 20f) / (tab.fontSizeSp * 0.62f)).toInt().coerceIn(44, 140)
            val visRows = ((maxHeight.value - 16f) / (tab.fontSizeSp + 4.5f)).toInt().coerceIn(10, 60)
            LaunchedEffect(visCols, visRows, tab.status) {
                mgr.updateSize(tab, visCols, visRows)
            }

            if (tab.directInput) {
                BasicTextField(
                    value = directFieldVal,
                    onValueChange = { next ->
                        if (next.composition != null) {
                            directFieldVal = next
                            return@BasicTextField
                        }
                        val t = next.text
                        when {
                            t.isEmpty() -> {
                                mgr.sendInput(tab, "\u007F")
                                directFieldVal = TextFieldValue(SSH_SENTINEL, TextRange(SSH_SENTINEL.length))
                            }
                            t == SSH_SENTINEL -> {
                                directFieldVal = TextFieldValue(SSH_SENTINEL, TextRange(SSH_SENTINEL.length))
                            }
                            else -> {
                                val payload = (if (t.startsWith(SSH_SENTINEL)) t.substring(SSH_SENTINEL.length) else t).replace("\n", "\r")
                                if (payload.isNotEmpty()) mgr.sendInput(tab, payload)
                                directFieldVal = TextFieldValue(SSH_SENTINEL, TextRange(SSH_SENTINEL.length))
                            }
                        }
                    },
                    singleLine = true,
                    textStyle = TextStyle(color = Color.Transparent, fontSize = 1.sp),
                    cursorBrush = SolidColor(Color.Transparent),
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.None,
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Text,
                        imeAction = ImeAction.Send,
                    ),
                    keyboardActions = KeyboardActions(
                        onSend = { mgr.sendInput(tab, "\r") },
                        onDone = { mgr.sendInput(tab, "\r") },
                    ),
                    modifier = Modifier
                        .size(1.dp)
                        .focusRequester(directFocusRequester)
                        .onFocusChanged { directFocused = it.isFocused }
                        .onPreviewKeyEvent { ev ->
                            if (ev.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                            val seq = when {
                                ev.isCtrlPressed && ev.key == Key.C -> "\u0003"
                                ev.isCtrlPressed && ev.key == Key.D -> "\u0004"
                                ev.isCtrlPressed && ev.key == Key.L -> {
                                    mgr.clearTab(tab)
                                    return@onPreviewKeyEvent true
                                }
                                ev.key == Key.Escape -> "\u001B"
                                ev.key == Key.Tab -> "\t"
                                ev.key == Key.Enter || ev.key == Key.NumPadEnter -> "\r"
                                ev.key == Key.Backspace -> "\u007F"
                                ev.key == Key.DirectionUp -> "\u001B[A"
                                ev.key == Key.DirectionDown -> "\u001B[B"
                                ev.key == Key.DirectionLeft -> "\u001B[D"
                                ev.key == Key.DirectionRight -> "\u001B[C"
                                else -> null
                            }
                            if (seq != null) {
                                mgr.sendInput(tab, seq)
                                true
                            } else {
                                false
                            }
                        },
                )
            }

            val tapMod = if (tab.directInput) {
                Modifier.clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) { focusDirect() }
            } else {
                Modifier
            }

            if (liveAlt) {
                Box(
                    Modifier
                        .fillMaxSize()
                        .verticalScroll(scrollState)
                        .horizontalScroll(hScrollState)
                        .then(tapMod)
                        .padding(horizontal = 10.dp, vertical = 8.dp),
                ) {
                    Text(liveOut, color = pal.text, fontFamily = Mono, fontSize = tab.fontSizeSp.sp, lineHeight = (tab.fontSizeSp + 4).sp, softWrap = false)
                }
            } else {
                Box(
                    Modifier
                        .fillMaxSize()
                        .verticalScroll(scrollState)
                        .then(tapMod)
                        .padding(horizontal = 12.dp, vertical = 10.dp),
                ) {
                    val body: @Composable () -> Unit = {
                        if (tab.status == "connecting" && liveOut.text.isEmpty()) {
                            Text("正在连接 SSH ${tab.profile.host}:${tab.profile.port}...", color = pal.muted, fontFamily = Mono, fontSize = tab.fontSizeSp.sp)
                        } else {
                            Text(liveOut, color = pal.text, fontFamily = Mono, fontSize = tab.fontSizeSp.sp, lineHeight = (tab.fontSizeSp + 5).sp)
                        }
                    }
                    if (selectMode) SelectionContainer { body() } else body()
                }
            }

            Row(
                Modifier
                    .align(Alignment.BottomEnd)
                    .padding(10.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (tab.directInput && !directFocused) {
                    Surface(
                        onClick = { focusDirect() },
                        shape = RoundedCornerShape(999.dp),
                        color = pal.goodBg.copy(alpha = 0.94f),
                        border = BorderStroke(1.dp, pal.good.copy(alpha = 0.7f)),
                    ) {
                        Row(Modifier.padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                            Icon(Icons.Outlined.Keyboard, null, tint = pal.goodFg, modifier = Modifier.size(15.dp))
                            Text("点击直输", color = pal.goodFg, fontSize = 11.sp)
                        }
                    }
                }
                if (!liveAlt && showJumpBottom) {
                    Surface(
                        onClick = { scope.launch { scrollState.animateScrollTo(scrollState.maxValue) } },
                        shape = RoundedCornerShape(999.dp),
                        color = pal.card.copy(alpha = 0.94f),
                        border = BorderStroke(1.dp, pal.border),
                    ) {
                        Row(Modifier.padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                            Icon(Icons.Outlined.KeyboardArrowDown, null, tint = pal.accent, modifier = Modifier.size(16.dp))
                            Text("底部", color = pal.text, fontSize = 11.sp)
                        }
                    }
                }
            }
        }

        HorizontalDivider(color = pal.border, thickness = 1.dp)

        // 底部双输入控制区
        Column(
            Modifier
                .fillMaxWidth()
                .background(pal.bar)
                .navigationBarsPadding()
                .imePadding(),
        ) {
            if (tab.directInput) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 8.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Row(
                        Modifier
                            .weight(1f)
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        SshKeyChip("命令栏", pal = pal, accent = true) {
                            tab.directInput = false
                            focusInput()
                        }
                        SshKeyChip("Esc", pal = pal) { mgr.sendInput(tab, "\u001B") }
                        SshKeyChip("Tab", pal = pal) { mgr.sendInput(tab, "\t") }
                        SshKeyChip("Ctrl+C", pal = pal, danger = true) { mgr.sendInput(tab, "\u0003") }
                        SshKeyChip("↑", pal = pal) { mgr.sendInput(tab, "\u001B[A") }
                        SshKeyChip("↓", pal = pal) { mgr.sendInput(tab, "\u001B[B") }
                        SshKeyChip("←", pal = pal) { mgr.sendInput(tab, "\u001B[D") }
                        SshKeyChip("→", pal = pal) { mgr.sendInput(tab, "\u001B[C") }
                        SshKeyChip("↵", pal = pal) { mgr.sendInput(tab, "\r") }
                        SshKeyChip("历史", pal = pal) { historyOpen = true }
                        SshKeyChip("清屏", pal = pal) { mgr.clearTab(tab) }
                        SshKeyChip("Ctrl+D", pal = pal) { mgr.sendInput(tab, "\u0004") }
                    }
                    Surface(
                        onClick = { focusDirect() },
                        shape = RoundedCornerShape(8.dp),
                        color = if (directFocused) pal.goodBg else pal.card,
                        border = BorderStroke(1.dp, if (directFocused) pal.good else pal.border),
                    ) {
                        Box(Modifier.padding(horizontal = 9.dp, vertical = 6.dp)) {
                            Icon(Icons.Outlined.Keyboard, null, tint = if (directFocused) pal.goodFg else pal.text, modifier = Modifier.size(16.dp))
                        }
                    }
                }
            } else {
                // Fish+Fig 补全条（含 FLAG / SUB / DIR / FILE / HIST）
                LazyRow(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(pal.subBar)
                        .padding(vertical = 5.dp),
                    contentPadding = PaddingValues(horizontal = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    items(suggestions, key = { "${it.kind.name}:${it.insertText}" }) { s ->
                        val (tagText, tagBg, tagFg) = when (s.kind) {
                            TermSuggestKind.DIR -> if (pal.isDark) Triple("DIR", Color(0xFF1E3A5F), Color(0xFF93C5FD)) else Triple("DIR", Color(0xFFDBEAFE), Color(0xFF1D4ED8))
                            TermSuggestKind.FILE -> if (pal.isDark) Triple("FILE", Color(0xFF164E63), Color(0xFF67E8F9)) else Triple("FILE", Color(0xFFCFFAFE), Color(0xFF0E7490))
                            TermSuggestKind.HISTORY -> if (pal.isDark) Triple("历史", Color(0xFF451A03), Color(0xFFFCD34D)) else Triple("历史", Color(0xFFFEF3C7), Color(0xFFB45309))
                            TermSuggestKind.FLAG -> if (pal.isDark) Triple("FLAG", Color(0xFF064E3B), Color(0xFF6EE7B7)) else Triple("FLAG", Color(0xFFD1FAE5), Color(0xFF047857))
                            TermSuggestKind.SUBCMD -> if (pal.isDark) Triple("子命令", Color(0xFF3B0764), Color(0xFFD8B4FE)) else Triple("子命令", Color(0xFFF3E8FF), Color(0xFF7E22CE))
                            TermSuggestKind.CMD -> if (pal.isDark) Triple("CMD", Color(0xFF1F2937), Color(0xFF9CA3AF)) else Triple("CMD", Color(0xFFE2E8F0), Color(0xFF475569))
                        }
                        Surface(
                            onClick = { applySuggestion(s) },
                            shape = RoundedCornerShape(9.dp),
                            color = pal.card,
                            border = BorderStroke(1.dp, pal.border),
                        ) {
                            Row(
                                Modifier.padding(horizontal = 8.dp, vertical = 5.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(5.dp),
                            ) {
                                Surface(color = tagBg, shape = RoundedCornerShape(4.dp)) {
                                    Text(tagText, color = tagFg, fontSize = 9.5.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(horizontal = 4.dp, vertical = 1.dp))
                                }
                                Text(s.label, color = pal.text, fontFamily = Mono, fontSize = 11.5.sp, maxLines = 1, softWrap = false)
                                if (s.hint.isNotBlank() && s.kind != TermSuggestKind.HISTORY) {
                                    Text(s.hint, color = pal.muted, fontSize = 10.sp, maxLines = 1, softWrap = false)
                                }
                            }
                        }
                    }
                }

                // 快捷按键栏
                Row(
                    Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .padding(horizontal = 8.dp, vertical = 5.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    SshKeyChip("Tab", pal = pal, accent = true) {
                        if (inlineGhost.isNotEmpty()) {
                            val next = inputVal.text + inlineGhost
                            inputVal = TextFieldValue(next, selection = TextRange(next.length))
                        } else if (inputVal.text.isNotBlank() && suggestions.isNotEmpty()) {
                            applySuggestion(suggestions.first())
                        } else {
                            mgr.sendInput(tab, "\t")
                        }
                    }
                    SshKeyChip(if (tab.history.isNotEmpty()) "历史(${tab.history.size})" else "历史", pal = pal) { historyOpen = true }
                    SshKeyChip("Ctrl+C", pal = pal, danger = true) { mgr.sendInput(tab, "\u0003") }
                    SshKeyChip("↑", pal = pal) { mgr.sendInput(tab, "\u001B[A") }
                    SshKeyChip("↓", pal = pal) { mgr.sendInput(tab, "\u001B[B") }
                    SshKeyChip("←", pal = pal) { mgr.sendInput(tab, "\u001B[D") }
                    SshKeyChip("→", pal = pal) { mgr.sendInput(tab, "\u001B[C") }
                    SshKeyChip("Esc", pal = pal) { mgr.sendInput(tab, "\u001B") }
                    listOf("/", "-", "|", "~", ".", "*").forEach { sym ->
                        SshKeyChip(sym, pal = pal) {
                            val t = inputVal.text
                            val s = inputVal.selection.min.coerceIn(0, t.length)
                            val e = inputVal.selection.max.coerceIn(0, t.length)
                            val next = t.substring(0, s) + sym + t.substring(e)
                            inputVal = TextFieldValue(next, selection = TextRange(s + sym.length))
                            focusInput()
                        }
                    }
                    SshKeyChip("Ctrl+D", pal = pal) { mgr.sendInput(tab, "\u0004") }
                    SshKeyChip("清屏", pal = pal) { mgr.clearTab(tab) }
                    SshKeyChip("重启主机", pal = pal, danger = true) { pendingPower = "reboot" }
                    SshKeyChip("关机主机", pal = pal, danger = true) { pendingPower = "poweroff" }
                }

                // 底部输入框（含 Fish 行内幽灵补全）
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(start = 10.dp, end = 10.dp, top = 4.dp, bottom = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        Modifier
                            .weight(1f)
                            .defaultMinSize(minHeight = 44.dp)
                            .clip(RoundedCornerShape(14.dp))
                            .background(pal.bg)
                            .border(if (inputFocused) 1.5.dp else 1.dp, if (inputFocused) pal.accent else pal.border, RoundedCornerShape(14.dp))
                            .clickable { focusInput() }
                            .padding(horizontal = 12.dp, vertical = 9.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("$", color = pal.good, fontFamily = Mono, fontSize = 13.sp, fontWeight = FontWeight.Bold)
                        Spacer(Modifier.width(8.dp))
                        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                            if (inputVal.text.isEmpty()) {
                                Text("输入 Linux 命令（Tab 接受幽灵建议）", color = pal.muted, fontFamily = Mono, fontSize = 12.5.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            } else if (inlineGhost.isNotEmpty()) {
                                Row {
                                    Text(inputVal.text, color = Color.Transparent, fontFamily = Mono, fontSize = 14.sp, maxLines = 1, softWrap = false)
                                    Text(inlineGhost, color = pal.ghost, fontFamily = Mono, fontSize = 14.sp, maxLines = 1, softWrap = false, overflow = TextOverflow.Clip)
                                }
                            }
                            BasicTextField(
                                value = inputVal,
                                onValueChange = { inputVal = it },
                                singleLine = true,
                                textStyle = TextStyle(color = pal.text, fontFamily = Mono, fontSize = 14.sp),
                                cursorBrush = SolidColor(pal.accent),
                                keyboardOptions = KeyboardOptions(
                                    capitalization = KeyboardCapitalization.None,
                                    autoCorrectEnabled = false,
                                    keyboardType = KeyboardType.Text,
                                    imeAction = ImeAction.Send,
                                ),
                                keyboardActions = KeyboardActions(onSend = { submitCmd() }),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .focusRequester(inputFocusRequester)
                                    .onFocusChanged { inputFocused = it.isFocused },
                            )
                        }
                    }

                    Surface(
                        onClick = { submitCmd() },
                        shape = RoundedCornerShape(14.dp),
                        color = if (tab.status == "open") pal.accent else pal.card,
                        modifier = Modifier.size(44.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            if (tab.status == "connecting") {
                                CircularProgressIndicator(color = pal.accentFg, strokeWidth = 2.dp, modifier = Modifier.size(18.dp))
                            } else {
                                Icon(Icons.AutoMirrored.Outlined.Send, null, tint = if (tab.status == "open") Color.White else pal.muted, modifier = Modifier.size(19.dp))
                            }
                        }
                    }
                }
            }
        }
    }

    if (historyOpen) {
        AlertDialog(
            onDismissRequest = { historyOpen = false },
            title = {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Icon(Icons.Outlined.History, null, modifier = Modifier.size(20.dp))
                        Text("SSH 命令历史 (${tab.history.size})")
                    }
                    if (tab.history.isNotEmpty()) {
                        TextButton(onClick = { tab.history.clear() }) { Text("清空") }
                    }
                }
            },
            text = {
                if (tab.history.isEmpty()) {
                    Text("暂无命令历史", style = MaterialTheme.typography.bodySmall)
                } else {
                    LazyColumn(Modifier.fillMaxWidth().height(280.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        items(tab.history.toList(), key = { it }) { cmd ->
                            Surface(
                                onClick = {
                                    historyOpen = false
                                    tab.directInput = false
                                    inputVal = TextFieldValue(cmd, selection = TextRange(cmd.length))
                                    focusInput()
                                },
                                shape = RoundedCornerShape(10.dp),
                                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(Modifier.padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                                    Text(cmd, fontFamily = Mono, fontSize = 12.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                                    IconButton(
                                        onClick = {
                                            historyOpen = false
                                            mgr.sendInput(tab, "$cmd\r")
                                            mgr.recordHistory(tab, cmd)
                                        },
                                        modifier = Modifier.size(34.dp),
                                    ) {
                                        Icon(Icons.Outlined.PlayArrow, "运行", tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(18.dp))
                                    }
                                }
                            }
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { historyOpen = false }) { Text(stringResource(R.string.close)) } },
        )
    }

    if (sftpOpen) {
        SshSftpBrowserDialog(
            mgr = mgr,
            tab = tab,
            onCd = { path ->
                sftpOpen = false
                mgr.sendInput(tab, "cd \"$path\"\r")
                tab.cwd = path
                tab.dirCache.clear()
            },
            onDismiss = { sftpOpen = false },
        )
    }
    pendingPower?.let { action ->
        AlertDialog(
            onDismissRequest = { pendingPower = null },
            title = { Text("确认${if (action == "reboot") "重启" else "关机"}远程主机") },
                        text = { Text("主机：${tab.profile.name}（${tab.profile.username}@${tab.profile.host}:${tab.profile.port}）\n\n将发送远程${if (action == "reboot") "重启" else "关机"}请求。服务器拒绝时会显示错误；若连接随操作中断，结果可能无法确认。") },
            confirmButton = { TextButton(onClick = { pendingPower = null; mgr.requestPower(tab, action) { powerResult = it } }) { Text("确认${if (action == "reboot") "重启" else "关机"}") } },
            dismissButton = { TextButton(onClick = { pendingPower = null }) { Text("取消") } },
        )
    }
    powerResult?.let { message ->
        AlertDialog(onDismissRequest = { powerResult = null }, title = { Text("远程操作结果") }, text = { Text(message) }, confirmButton = { TextButton(onClick = { powerResult = null }) { Text("知道了") } })
    }
}

@Composable
private fun SshSftpBrowserDialog(
    mgr: SshTerminalManager,
    tab: SshTabState,
    onCd: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    var cwd by remember { mutableStateOf(tab.cwd.ifBlank { "~" }) }
    var entries by remember { mutableStateOf<List<SftpFileEntry>>(emptyList()) }
    var loading by remember { mutableStateOf(false) }
    var err by remember { mutableStateOf<String?>(null) }

    fun load(path: String) {
        scope.launch {
            loading = true
            err = null
            val res = mgr.sftpList(tab, path)
            loading = false
            res.onSuccess { (resolved, list) ->
                cwd = resolved
                entries = list
            }.onFailure {
                err = it.message
            }
        }
    }

    val uploadPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            loading = true
            val name = queryDocName(ctx, uri) ?: "upload.bin"
            val bytes = withContext(Dispatchers.IO) {
                ctx.contentResolver.openInputStream(uri)?.use { it.readBytes() }
            }
            if (bytes != null) {
                val target = if (cwd == "/") "/$name" else "${cwd.trimEnd('/')}/$name"
                val r = mgr.sftpUploadAll(tab, target, bytes)
                if (r.isSuccess) {
                    Toast.makeText(ctx, "已上传 $name", Toast.LENGTH_SHORT).show()
                    load(cwd)
                } else {
                    err = r.exceptionOrNull()?.message
                    loading = false
                }
            } else {
                loading = false
            }
        }
    }

    LaunchedEffect(Unit) { load(cwd) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Column {
                Text("SFTP 文件管理", style = MaterialTheme.typography.titleMedium)
                Text(cwd, fontFamily = Mono, fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        },
        text = {
            Column(Modifier.fillMaxWidth().height(340.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    OutlinedButton(
                        onClick = {
                            val idx = cwd.trimEnd('/').lastIndexOf('/')
                            load(if (idx <= 0) "/" else cwd.substring(0, idx))
                        },
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                    ) { Text("上级", fontSize = 12.sp) }
                    OutlinedButton(
                        onClick = { onCd(cwd) },
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                    ) { Text("终端 cd", fontSize = 12.sp) }
                    OutlinedButton(
                        onClick = { uploadPicker.launch(arrayOf("*/*")) },
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                    ) {
                        Icon(Icons.Outlined.UploadFile, null, modifier = Modifier.size(15.dp))
                        Spacer(Modifier.width(4.dp))
                        Text("上传", fontSize = 12.sp)
                    }
                }
                err?.let { Text(it, color = MaterialTheme.colorScheme.error, fontSize = 12.sp) }
                if (loading && entries.isEmpty()) {
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator(Modifier.size(24.dp)) }
                } else {
                    LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        items(entries, key = { it.path }) { e ->
                            Surface(
                                onClick = { if (e.isDir) load(e.path) },
                                shape = RoundedCornerShape(8.dp),
                                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(Modifier.padding(horizontal = 10.dp, vertical = 7.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    if (e.isDir) {
                                        Icon(Icons.Outlined.Folder, null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(18.dp))
                                    }
                                    Text(e.name, fontFamily = Mono, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                                    if (!e.isDir) {
                                        IconButton(
                                            onClick = {
                                                scope.launch {
                                                    val r = mgr.sftpDownloadAll(tab, e.path)
                                                    r.onSuccess { data ->
                                                        val saved = withContext(Dispatchers.IO) {
                                                            ClipFiles.saveStreamToDownloads(
                                                                ctx,
                                                                emptyList(),
                                                                e.name,
                                                                "application/octet-stream",
                                                            ) { out -> out.write(data) }
                                                        }
                                                        Toast.makeText(ctx, if (saved != null) "已保存到下载目录: ${e.name}" else "保存失败", Toast.LENGTH_SHORT).show()
                                                    }.onFailure { ex ->
                                                        Toast.makeText(ctx, ex.message ?: "下载失败", Toast.LENGTH_SHORT).show()
                                                    }
                                                }
                                            },
                                            modifier = Modifier.size(28.dp),
                                        ) {
                                            Icon(Icons.Outlined.Download, "下载", modifier = Modifier.size(16.dp))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.close)) } },
    )
}

private fun queryDocName(ctx: Context, uri: Uri): String? = runCatching {
    ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
        if (c.moveToFirst()) c.getString(0) else null
    }
}.getOrNull()

@Composable
fun SshHostEditorDialog(
    initial: SshHostProfile?,
    existingGroups: List<String> = emptyList(),
    onDismiss: () -> Unit,
    onSave: (SshHostProfile, Boolean) -> Unit,
) {
    var name by remember { mutableStateOf(initial?.name.orEmpty()) }
    var group by remember { mutableStateOf(initial?.group.orEmpty()) }
    var host by remember { mutableStateOf(initial?.host.orEmpty()) }
    var port by remember { mutableStateOf((initial?.port ?: 22).toString()) }
    var username by remember { mutableStateOf(initial?.username ?: "root") }
    var authType by remember { mutableStateOf(initial?.authType ?: "password") }
    var password by remember { mutableStateOf(initial?.password.orEmpty()) }
    var privateKey by remember { mutableStateOf(initial?.privateKey.orEmpty()) }
    var passphrase by remember { mutableStateOf(initial?.passphrase.orEmpty()) }
    var useJump by remember { mutableStateOf(initial?.jump != null) }
    var jumpHost by remember { mutableStateOf(initial?.jump?.host.orEmpty()) }
    var jumpPort by remember { mutableStateOf((initial?.jump?.port ?: 22).toString()) }
    var jumpUser by remember { mutableStateOf(initial?.jump?.username ?: "root") }
    var jumpPass by remember { mutableStateOf(initial?.jump?.password.orEmpty()) }
    var jumpPrivateKey by remember { mutableStateOf(initial?.jump?.privateKey.orEmpty()) }
    var jumpPassphrase by remember { mutableStateOf(initial?.jump?.passphrase.orEmpty()) }
    val needsCredentialEntry = initial != null && SshCredentialVault.requiresCredentials(initial)

    fun buildProfile(): SshHostProfile? {
        if (host.isBlank()) return null
        return SshHostProfile(
            id = initial?.id ?: UUID.randomUUID().toString(),
            name = name.ifBlank { "$username@$host" },
            host = host.trim(),
            port = port.toIntOrNull()?.coerceIn(1, 65535) ?: 22,
            username = username.trim().ifBlank { "root" },
            authType = authType,
            password = if (authType == "password") password else "",
            privateKey = if (authType == "key") privateKey else "",
            passphrase = if (authType == "key") passphrase else "",
            jump = if (useJump && jumpHost.isNotBlank()) {
                SshJumpHost(
                    host = jumpHost.trim(),
                    port = jumpPort.toIntOrNull()?.coerceIn(1, 65535) ?: 22,
                    username = jumpUser.trim().ifBlank { "root" },
                    password = jumpPass,
                    privateKey = jumpPrivateKey,
                    passphrase = jumpPassphrase,
                )
            } else {
                null
            },
            group = group.trim().ifEmpty { null },
        )
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(26.dp),
        title = { Text(if (initial != null) "编辑 SSH 主机" else "添加 SSH 主机") },
        text = {
            Column(
                Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (needsCredentialEntry) {
                    Text(
                        "此设备尚未保存该主机的登录凭据，请输入密码或私钥后连接。凭据仅保存在本机。",
                        color = MaterialTheme.colorScheme.primary,
                        fontSize = 12.sp,
                    )
                }
                OutlinedTextField(value = name, onValueChange = { name = it }, singleLine = true, label = { Text("备注名") }, modifier = Modifier.fillMaxWidth())
                OutlinedTextField(value = group, onValueChange = { group = it }, singleLine = true, label = { Text("分组（可选）") }, placeholder = { Text("如 生产环境 / 实验室") }, modifier = Modifier.fillMaxWidth())
                if (existingGroups.isNotEmpty()) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        existingGroups.forEach { g ->
                            FilterChip(
                                selected = group.trim() == g,
                                onClick = { group = g },
                                label = { Text(g, fontSize = 11.sp) },
                            )
                        }
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    OutlinedTextField(value = host, onValueChange = { host = it }, singleLine = true, label = { Text("IP / *.ts.net / 域名") }, modifier = Modifier.weight(1f))
                    OutlinedTextField(value = port, onValueChange = { port = it }, singleLine = true, label = { Text("端口") }, modifier = Modifier.width(78.dp))
                }
                OutlinedTextField(value = username, onValueChange = { username = it }, singleLine = true, label = { Text("用户名") }, modifier = Modifier.fillMaxWidth())
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("password" to "密码", "key" to "私钥", "none" to "免密").forEach { (k, label) ->
                        FilterChip(selected = authType == k, onClick = { authType = k }, label = { Text(label, fontSize = 11.5.sp) })
                    }
                }
                if (authType == "password") {
                    OutlinedTextField(value = password, onValueChange = { password = it }, singleLine = true, visualTransformation = PasswordVisualTransformation(), label = { Text("密码") }, modifier = Modifier.fillMaxWidth())
                } else if (authType == "key") {
                    OutlinedTextField(value = privateKey, onValueChange = { privateKey = it }, maxLines = 4, label = { Text("私钥 PEM") }, modifier = Modifier.fillMaxWidth())
                    OutlinedTextField(value = passphrase, onValueChange = { passphrase = it }, singleLine = true, visualTransformation = PasswordVisualTransformation(), label = { Text("私钥口令（可选）") }, modifier = Modifier.fillMaxWidth())
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(checked = useJump, onCheckedChange = { useJump = it })
                    Text("经跳板机 (JumpHost) 连接", fontSize = 12.5.sp)
                }
                if (useJump) {
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        OutlinedTextField(value = jumpHost, onValueChange = { jumpHost = it }, singleLine = true, label = { Text("跳板机地址") }, modifier = Modifier.weight(1f))
                        OutlinedTextField(value = jumpPort, onValueChange = { jumpPort = it }, singleLine = true, label = { Text("端口") }, modifier = Modifier.width(78.dp))
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        OutlinedTextField(value = jumpUser, onValueChange = { jumpUser = it }, singleLine = true, label = { Text("用户") }, modifier = Modifier.weight(1f))
                        OutlinedTextField(value = jumpPass, onValueChange = { jumpPass = it }, singleLine = true, visualTransformation = PasswordVisualTransformation(), label = { Text("密码") }, modifier = Modifier.weight(1f))
                    }
                    OutlinedTextField(value = jumpPrivateKey, onValueChange = { jumpPrivateKey = it }, maxLines = 4, label = { Text("跳板机私钥（可选）") }, modifier = Modifier.fillMaxWidth())
                    OutlinedTextField(value = jumpPassphrase, onValueChange = { jumpPassphrase = it }, singleLine = true, visualTransformation = PasswordVisualTransformation(), label = { Text("私钥口令（可选）") }, modifier = Modifier.fillMaxWidth())
                }
            }
        },
        confirmButton = {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                TextButton(onClick = { buildProfile()?.let { onSave(it, false) } }) { Text("保存") }
                Button(onClick = { buildProfile()?.let { onSave(it, true) } }) { Text("连接") }
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}

@Composable
private fun SshKeyChip(
    label: String,
    pal: SshPalette,
    accent: Boolean = false,
    danger: Boolean = false,
    onClick: () -> Unit,
) {
    val bg = when {
        accent -> pal.accentBg
        danger -> pal.dangerBg
        else -> pal.card
    }
    val fg = when {
        accent -> pal.accentFg
        danger -> pal.dangerFg
        else -> pal.text
    }
    val border = when {
        accent -> BorderStroke(1.dp, pal.accent.copy(alpha = 0.42f))
        danger -> BorderStroke(1.dp, pal.danger.copy(alpha = 0.36f))
        else -> null
    }
    Surface(onClick = onClick, shape = RoundedCornerShape(10.dp), color = bg, border = border) {
        Text(
            text = label,
            color = fg,
            fontFamily = Mono,
            fontSize = 11.5.sp,
            fontWeight = FontWeight.Medium,
            maxLines = 1,
            softWrap = false,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
        )
    }
}
