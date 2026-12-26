package app.airhand.android.core

import org.json.JSONArray
import org.json.JSONObject
import kotlin.math.roundToInt

/** 视频编码格式，与 Rust 的 `airhand_proto::session::Codec` 对应（JSON 里是 `wire`，媒体包头里是 `id`） */
enum class Codec(val id: Int, val wire: String, val mime: String, val label: String) {
    H264(0, "h264", "video/avc", "H.264"),
    H265(1, "h265", "video/hevc", "H.265 / HEVC"),
    AV1(2, "av1", "video/av01", "AV1");

    companion object {
        /** 不分大小写：之前的版本在设置里存的是 "H264" 这样的 */
        fun fromWire(s: String?): Codec? = entries.firstOrNull { it.wire.equals(s, ignoreCase = true) }
        /** 媒体包头里的编号；不认识的格式（对方版本更新）为 null，不猜成 H.264 */
        fun fromId(id: Int): Codec? = entries.firstOrNull { it.id == id }

        /** 压缩率从高到低（与桌面控制台相同：AV1 > HEVC > H.264） */
        val PRIORITY = listOf(AV1, H265, H264)
    }
}

/** 画质设置，与 `QualitySettings` 对应（JSON 是 camelCase，和其它界面 JSON 一样） */
data class Quality(
    val fps: Int,
    val kbps: Int,
    val maxShort: Int,
    val adaptive: Boolean = true,
    val codec: Codec = Codec.H264,
    val hdr: Boolean = false,
    val drawCursor: Boolean = false,
) {
    fun toJson(): JSONObject = JSONObject()
        .put("fps", fps)
        .put("bitrateKbps", kbps)
        .put("maxShort", maxShort)
        .put("adaptive", adaptive)
        .put("codec", codec.wire)
        .apply {
            if (hdr) put("hdr", true)
            if (drawCursor) put("drawCursor", true)
        }
}

/** 画质预设：与桌面控制台（client/src/lib/presets.ts）相同 */
enum class Preset(val id: String, val fps: Int, val kbps: Int, val maxShort: Int, val adaptive: Boolean = true) {
    SAVER("saver", 24, 1200, 720),
    BALANCED("balanced", 30, 4000, 1080),
    SMOOTH("smooth", 60, 12000, 1080),
    HD("hd", 60, 24000, 1440),
    NATIVE("native", 60, 30000, 0),
    ULTRA("ultra", 90, 60000, 0),
    EXTREME("extreme", 120, 150000, 0);

    fun quality(codec: Codec, hdr: Boolean = false) =
        Quality(fps, kbps, maxShort, adaptive, codec, hdr)

    /** 按目标帧率生成画质设置：高于预设帧率时按比例放宽码率上限（仍受自适应码率控制） */
    fun qualityForFps(codec: Codec, targetFps: Int, hdr: Boolean = false): Quality {
        val chosenFps = targetFps.coerceIn(1, VirtualDisplaySpec.MAX_HZ)
        val scaledKbps = if (chosenFps > fps) {
            ((kbps.toLong() * (fps + chosenFps)) / (2L * fps)).toInt().coerceAtMost(200_000)
        } else {
            kbps
        }
        return Quality(chosenFps, scaledKbps, maxShort, adaptive, codec, hdr)
    }

    /** 副屏按显示器刷新率调整高帧率档，省流和均衡保留各自的帧率上限。 */
    fun monitorQuality(codec: Codec, hz: Int, hdr: Boolean = false): Quality =
        qualityForFps(codec, if (fps >= 60) hz else fps, hdr).copy(drawCursor = true)

    companion object {
        val DEFAULT = BALANCED
        fun of(id: String?) = entries.firstOrNull { it.id == id } ?: DEFAULT
        fun match(q: Quality) = entries.firstOrNull {
            it.fps == q.fps && it.kbps == q.kbps && it.maxShort == q.maxShort && it.adaptive == q.adaptive
        }

        fun withFrameRate(q: Quality, fps: Int): Quality {
            val rate = fps.coerceIn(1, VirtualDisplaySpec.MAX_HZ)
            val preset = entries.firstOrNull {
                it.qualityForFps(q.codec, q.fps, q.hdr).copy(drawCursor = q.drawCursor) == q
            }
            return q.copy(fps = rate, kbps = preset?.qualityForFps(q.codec, rate)?.kbps ?: q.kbps)
        }

        fun matchMonitor(q: Quality): Preset? = entries.firstOrNull {
            it.monitorQuality(q.codec, q.fps, q.hdr) == q
        }

        /** 即使单独调整了帧率（如 90 / 120 fps），也识别当前对应的清晰度档位 */
        fun matchClarity(q: Quality): Preset? = match(q) ?: when (q.maxShort) {
            0 -> when {
                q.kbps >= 100_000 && (q.fps >= 120 || !q.adaptive) -> EXTREME
                q.fps >= 90 && q.kbps >= 50_000 -> ULTRA
                else -> NATIVE
            }
            1440 -> HD
            1080 -> if (q.fps >= 45 || q.kbps >= 6000) SMOOTH else BALANCED
            720 -> SAVER
            else -> null
        }
    }
}

/**
 * 显示给用户的问题，与 Rust 的 `airhand_link::Problem` 对应（JSON 以 kind 区分）。
 * 文字由 [Messages] 按本机语言生成。
 */
data class Problem(
    val kind: String,
    val detail: String? = null,
    val server: Int? = null,
    val client: Int? = null,
    /** peerIncompatible：对方和本机的会话版本（对方的大就是本机该更新） */
    val peer: Int? = null,
    val ours: Int? = null,
) {
    /** 对方有意结束，或者要用户来决定（对方的身份变了、要配对码、版本不兼容），不应该自动重连 */
    val isFinal get() = kind in FINAL

    /**
     * 端到端握手的问题：要用户输入配对码。对方的身份变了也是：用户确认是对方重装了之后重新配对，
     * 不能不验证就换成新的身份（见 airhand_proto::handshake 的"身份"）
     */
    val needsPairing get() =
        kind == "pairingRequired" || kind == "pairingFailed" || kind == "pairingUnavailable" || kind == "hostKeyChanged"

    companion object {
        private val FINAL = setOf(
            "kicked", "codeChanged", "hostKeyChanged", "pairingRequired", "pairingFailed", "pairingUnavailable", "connectionRejected", "peerIncompatible",
        )

        fun parse(o: JSONObject?): Problem = if (o == null) Problem("failed", "?") else Problem(
            kind = o.optString("kind", "failed"),
            detail = o.optStringOrNull("detail"),
            server = if (o.has("server")) o.optInt("server") else null,
            client = if (o.has("client")) o.optInt("client") else null,
            peer = if (o.has("peer")) o.optInt("peer") else null,
            ours = if (o.has("ours")) o.optInt("ours") else null,
        )
    }
}

/** 与中转服务器的连接状态 */
sealed interface ServerState {
    data object Unconfigured : ServerState
    data object Connecting : ServerState
    data object Connected : ServerState
    data class Disconnected(val reason: Problem) : ServerState

    companion object {
        fun parse(o: JSONObject): ServerState = when (o.optString("state")) {
            "unconfigured" -> Unconfigured
            "connected" -> Connected
            "disconnected" -> Disconnected(Problem.parse(o.optJSONObject("reason")))
            else -> Connecting
        }
    }
}

data class DisplayInfo(val index: Int, val name: String, val width: Int, val height: Int, val primary: Boolean) {
    fun toJson(): JSONObject = JSONObject()
        .put("index", index).put("name", name).put("x", 0).put("y", 0)
        .put("width", width).put("height", height).put("primary", primary)

    companion object {
        fun parse(o: JSONObject) = DisplayInfo(
            o.optInt("index"), o.optString("name"), o.optInt("width"), o.optInt("height"), o.optBoolean("primary"),
        )

        fun parseList(a: JSONArray?): List<DisplayInfo> =
            if (a == null) emptyList() else (0 until a.length()).map { parse(a.getJSONObject(it)) }
    }
}

/** 被控端会话开始时的信息（`SessionEvent::Hello`） */
data class HostHello(
    val hostname: String,
    val os: String,
    val version: String,
    val displays: List<DisplayInfo>,
    val current: Int,
    val codecs: List<Codec>,
    val platform: OsKind,
    /** 能接收多点触摸 */
    val touch: Boolean,
    /** 支持的系统操作（返回、主页……） */
    val actions: List<SystemAction>,
    /** 主机明确声明支持 lock / sleep / restart / shutdown。旧版仅 Windows 默认为支持。 */
    val supportsPower: Boolean = platform == OsKind.WINDOWS,
    /** 主机支持经 `FsReq::Snapshot` 返回加密低分辨率桌面缩略图。 */
    val supportsPreview: Boolean = false,
)

/** 系统操作，与 Rust 的 `airhand_proto::session::SystemAction` 对应（JSON 里的名字是 camelCase） */
enum class SystemAction(val wire: String) {
    BACK("back"),
    HOME("home"),
    RECENTS("recents"),
    NOTIFICATIONS("notifications"),
    QUICK_SETTINGS("quickSettings"),
    SCREENSHOT("screenshot"),
    LOCK_SCREEN("lockScreen"),
    POWER_MENU("powerMenu"),
    VOLUME_UP("volumeUp"),
    VOLUME_DOWN("volumeDown");

    companion object {
        fun fromWire(s: String?) = entries.firstOrNull { it.wire == s }
    }
}

data class EncoderInfo(val codec: Codec, val name: String, val hardware: Boolean, val width: Int, val height: Int)

/** 被控端发来的提示（`NoticeView`）。`active`：`awdl` 的（对方 Mac 走 Wi-Fi、AWDL 开着；false 是撤下） */
data class Notice(
    val kind: String,
    val detail: String? = null,
    val screen: Boolean = false,
    val input: Boolean = false,
    val active: Boolean = false,
    val retryAfterSecs: Long = 0L,
)

/** 单个管线阶段的 P50 / P95 耗时（毫秒） */
data class StageMetric(val p50: Float, val p95: Float)

/** 被控端与网络阶段耗时（毫秒） */
data class PipelineStages(
    val captureMs: StageMetric,
    val encodeMs: StageMetric,
    val sendMs: StageMetric,
    val netMs: StageMetric? = null,
)

enum class PathKind {
    RELAY,
    LAN,
    TAILSCALE,
    P2P;

    companion object {
        fun fromWire(s: String?): PathKind? = when (s) {
            "relay" -> RELAY
            "lan" -> LAN
            "tailscale" -> TAILSCALE
            "p2p" -> P2P
            else -> null
        }
    }
}

data class DiscoveredHost(
    val hostName: String,
    val os: String,
    val hostKey: String,
    val directPort: Int,
    val addrs: List<String>,
    val pathKind: PathKind,
)

/**
 * `direct`：画面是从直连来的（两台设备之间打通的路，不经过服务器），否则经过中转。
 * `jitterMs`：往返时延前后两次相差多少（平滑过），还没量过两次时为 null；
 * `stallPct`：最近收到的画面里受丢包影响的占百分之几（等重传卡住过的，或者收到了却解不了、跳过的）；
 * `fecRecovered`：本统计窗口内由 RS-FEC 零重传恢复的包数；`rawLossPct`：FEC 恢复前的原始无线丢包率（%）。
 */
data class Stats(
    val fps: Float,
    val kbps: Float,
    val rttMs: Float?,
    val width: Int,
    val height: Int,
    val direct: Boolean,
    val jitterMs: Float?,
    val stallPct: Float,
    val fecRecovered: Long = 0L,
    val rawLossPct: Float = 0f,
    val stages: PipelineStages? = null,
    val targetKbps: Int? = null,
    val encoderKbps: Int? = null,
    val targetFps: Int? = null,
    val hostFps: Float? = null,
    val dropCapture: Int = 0,
    val dropNet: Int = 0,
    val nic: String? = null,
    val hostNic: String? = null,
    val pathKind: PathKind? = null,
)

/** 本机的视频解码器（画面上方的状态信息用）：`hardware` 是不是硬件解码；`decodeMs` 一帧解码要多久（平滑过），还没解出来时为 null */
data class DecoderStats(
    val codec: Codec,
    val name: String,
    val hardware: Boolean,
    val decodeMs: Float?,
    /** Remote packet arrival through decoded output, including Android-side queueing. */
    val receiveToDecodeMs: Float? = null,
    val decodeP50Ms: Float? = null,
    val decodeP95Ms: Float? = null,
    val recvToDecodeP50Ms: Float? = null,
    val recvToDecodeP95Ms: Float? = null,
    val presentP50Ms: Float? = null,
    val presentP95Ms: Float? = null,
    val renderedFps: Float? = null,
    val frameGapP95Ms: Float? = null,
    val dropDecode: Int = 0,
    val dropRenderExpired: Int = 0,
)

/** 本轮 P2P 打洞实时诊断快照（`SessionEvent::DirectDiag`），便于查看与复制排障 */
data class DirectDiag(
    val round: Int,
    val stage: String,
    val oursV6: Int,
    val oursV4: Int,
    val theirsV6: Int,
    val theirsV4: Int,
    val hardNat: Boolean,
    val relayMasked: Boolean,
    val discoRx: Int,
    val birthday: Boolean,
    val peer: String?,
    val detail: String?,
) {
    fun summary(): String = buildString {
        append("P2P R$round [$stage]")
        append(" me(v6=$oursV6,v4=$oursV4) peer(v6=$theirsV6,v4=$theirsV4)")
        if (hardNat) append(" hardNAT")
        if (relayMasked) append(" DPI")
        append(" disco=$discoRx")
        if (birthday) append(" bday")
        if (!peer.isNullOrBlank()) append(" -> $peer")
        if (!detail.isNullOrBlank()) append(" ($detail)")
    }
}

/**
 * 被控端是哪种系统：决定默认的操作方式、快捷键和导航键。
 * 连上之后以被控端报告的平台（`HostHello.platform`）为准；连上之前（例如"我的设备"里的图标）按系统名称猜
 */
enum class OsKind(val wire: String) {
    WINDOWS("windows"), MAC("mac"), LINUX("linux"), ANDROID("android"), IOS("ios"), UNKNOWN("");

    companion object {
        fun fromWire(s: String?): OsKind = entries.firstOrNull { it.wire == s && s.isNotEmpty() } ?: UNKNOWN

        fun of(os: String?): OsKind {
            val s = os?.lowercase() ?: return UNKNOWN
            return when {
                s.contains("android") -> ANDROID
                s.startsWith("ios") || s.startsWith("ipados") || s.contains("iphone") || s.contains("ipad") -> IOS
                s.contains("windows") || Regex("""\bwin(?:32|64)?\b""").containsMatchIn(s) -> WINDOWS
                s.contains("mac") || s.contains("os x") || s.contains("darwin") -> MAC
                listOf("linux", "ubuntu", "debian", "fedora", "centos", "rocky", "alma", "arch", "alpine", "nixos", "suse", "mint", "manjaro", "kali", "gentoo")
                    .any { distro -> s.startsWith(distro) || s.contains(" $distro") || s.contains(distro) } -> LINUX
                else -> UNKNOWN
            }
        }
    }
}

/**
 * 被控端的防窥模式（会话事件 `privacy` 的 `state`），与 Rust 的 `airhand_proto::session::PrivacyState` 对应。
 * 对方是装了虚拟显示器驱动的 Windows、允许了"辅助功能"的 Mac 时才会说；不支持的被控端不说，界面也就没有这个开关
 */
enum class PrivacyState(val wire: String) {
    /** 这台被控端开不了：Windows 没装虚拟显示器驱动 / 不是为所有用户安装的；Mac 没允许"辅助功能" */
    UNAVAILABLE("unavailable"),

    /** 被控端的设置不允许（config.toml 的 privacy_mode） */
    NOT_ALLOWED("notAllowed"),
    OFF("off"),

    /** 正在打开（Windows 换成虚拟显示器要几秒钟） */
    STARTING("starting"),
    ON("on"),

    /** 刚才没能打开（对方已经恢复原样），detail 是原因 */
    FAILED("failed");

    /** 开关是开着的：开着或者正在打开 */
    val active get() = this == ON || this == STARTING

    /** 这台被控端能开（开关可以点） */
    val usable get() = this != UNAVAILABLE && this != NOT_ALLOWED

    companion object {
        /** 不认识的（对方版本新增的；Rust 那边已经报成 unavailable，这里再保险一次）当作开不了 */
        fun fromWire(s: String?): PrivacyState = entries.firstOrNull { it.wire == s } ?: UNAVAILABLE
    }
}

/** 扩展虚拟显示器（无线副屏）规格，与 Rust 的 `airhand_proto::session::VirtualDisplaySpec` 对应 */
data class VirtualDisplaySpec(
    val width: Int,
    val height: Int,
    val hz: Int = 60,
    val hidpi: Boolean = false,
) {
    fun toJson(): JSONObject = JSONObject()
        .put("width", width)
        .put("height", height)
        .put("hz", hz)
        .put("hidpi", hidpi)

    fun swapped(): VirtualDisplaySpec = copy(width = height, height = width)

    fun adaptedTo(
        windowWidth: Int,
        windowHeight: Int,
        followScreen: Boolean,
        rotateWithWindow: Boolean,
        oppositeOrientation: Boolean,
    ): VirtualDisplaySpec {
        if (windowWidth <= 0 || windowHeight <= 0) return this
        if (followScreen) return matchScreen(windowWidth, windowHeight, hz, hidpi)
        if (!rotateWithWindow || windowWidth == windowHeight) return this
        val wantLandscape = (windowWidth > windowHeight) != oppositeOrientation
        return if (wantLandscape != (width > height)) swapped() else this
    }

    companion object {
        const val MAX_HZ = 240
        val REFRESH_RATES = listOf(60, 90, 120, 144, 165, 180, MAX_HZ)

        /** Allow fractional panel rates without rounding up to an unsupported display mode. */
        fun snapHz(rawHz: Float): Int = REFRESH_RATES.lastOrNull { it <= rawHz + 1f } ?: 60

        /** 按同一缩放因子匹配窗口，兼顾小窗、超宽屏和竖屏，输出协议支持的偶数像素。 */
        fun matchScreen(screenW: Int, screenH: Int, hz: Int = 60, hidpi: Boolean = false): VirtualDisplaySpec {
            val w = screenW.coerceAtLeast(1)
            val h = screenH.coerceAtLeast(1)
            val scale = maxOf(1.0, 480.0 / minOf(w, h)).coerceAtMost(minOf(3840.0 / maxOf(w, h), 2160.0 / minOf(w, h)))
            fun even(side: Int) = ((side * scale / 2).roundToInt() * 2).coerceIn(480, 3840)
            return VirtualDisplaySpec(even(w), even(h), hz.coerceIn(30, MAX_HZ), hidpi)
        }

        fun validSide(value: Int) = value in 480..3840 && value % 2 == 0
    }
}

/** 被控端的扩展虚拟显示器（无线副屏）状态，与 Rust 的 `airhand_proto::session::ExtendState` 对应 */
enum class ExtendState(val wire: String) {
    UNAVAILABLE("unavailable"),
    NOT_ALLOWED("notAllowed"),
    OFF("off"),
    STARTING("starting"),
    ON("on"),
    FAILED("failed");

    val active get() = this == ON || this == STARTING
    val usable get() = this != UNAVAILABLE && this != NOT_ALLOWED

    companion object {
        fun fromWire(s: String?): ExtendState = entries.firstOrNull { it.wire == s } ?: UNAVAILABLE
    }
}

object Code {
    /** 用户输入的控制码 → 6 位数字（允许空格 / 短横线），不合法返回 null。规则与 `airhand_proto::parse_code` 相同 */
    fun parse(input: String): String? {
        val digits = input.filter { !it.isWhitespace() && it != '-' }
        if (digits.length != 6 || !digits.all { it in '0'..'9' } || digits[0] == '0') return null
        return digits
    }

    /** 从任意文本里找出一个控制码（例如粘贴的是"控制码：123 456"） */
    fun find(text: String?): String? {
        if (text == null || text.length > 200) return null
        val m = Regex("(?<!\\d)([1-9]\\d{2})[\\s-]?(\\d{3})(?!\\d)").find(text) ?: return null
        return m.groupValues[1] + m.groupValues[2]
    }

    fun format(code: String): String = if (code.length == 6) code.substring(0, 3) + " " + code.substring(3) else code
}

fun JSONObject.optStringOrNull(key: String): String? = if (has(key) && !isNull(key)) optString(key) else null

fun hex(b: ByteArray): String = b.joinToString("") { "%02x".format(it) }
