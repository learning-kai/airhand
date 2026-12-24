package app.airhand.android.controller

import app.airhand.android.core.Codec
import app.airhand.android.core.Quality
import app.airhand.android.core.VirtualDisplaySpec
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * 媒体包：画面、光标、声音（格式见 `crates/airhand-proto/src/media.rs`；被控端打包，Rust 核心原样交过来）。
 * 样例在 `crates/airhand-link/tests/protocol.json`，ProtocolTest 检查这里的解析和它一致。
 *
 * 头（小端）+ 数据：
 * `0 类型 u8（1 画面 / 2 光标 / 3 声音）| 1 标志 u8 | 2 编码格式 u8（光标：槽位）| 3 头的长度 u8（现在是 24）|
 *  4 序号 u32 | 8 宽 u16 | 10 高 u16 | 12 热点 x u16 | 14 热点 y u16 | 16 采集时间 u64（微秒，被控端时钟）`
 *
 * 头可以变长：以后的版本把新字段加在第 24 字节之后，负载从"头的长度"处开始。所以负载一定从 [payload] 给出的位置取，
 * 不认识的标志位、保留字节、24 字节之后的部分都不管；头的长度不对的包丢掉（[kind] 为 0）。
 *
 * 光标形状按槽位缓存（动画光标反复用到的那几帧只传一次）：标志 bit1 = 新形状（RGBA 在头后面），存进槽位并换成它；
 * bit2 = 换成槽位里已有的形状；都没有 = 形状没变。槽位只在一个会话里有效。
 * bit0 = 可见；bit3 = 光标已经画在画面里了（被控端改用了软件光标，例如 Windows 拖动、缩放窗口时）：
 * 鼠标照常用绝对坐标，本地光标画不画看设置（默认画，见 RemoteView）。
 */
object Media {
    /** 头最短的长度（本版本写的长度） */
    const val HEADER = 24
    const val VIDEO = 1
    const val CURSOR = 2
    const val AUDIO = 3
    const val EXT_COLOR_HDR = 2
    const val EXT_TIMING = 3

    /** 单帧端到端阶段时间戳（`EXT_TIMING`，与 Rust `airhand_proto::media::FrameTiming` 16 字节一致） */
    data class FrameTiming(
        val frameId: Int,
        val encodeStartUs: Long,
        val encodeEndUs: Long,
        val sendUs: Long,
    )

    /** 色彩空间与 HDR10 静态元数据（`EXT_COLOR_HDR`，与 Rust `airhand_proto::media::ColorHdr` 12 字节一致） */
    data class ColorHdr(
        val bitDepth: Int,
        val primaries: Int,
        val transfer: Int,
        val matrixAndRange: Int,
        val maxCll: Int,
        val maxFall: Int,
        val maxMasteringNits: Int,
        val sdrWhiteNits: Int,
    ) {
        val isHdr10: Boolean get() = bitDepth == 10 && primaries == 9 && transfer == 16
        val fullRange: Boolean get() = (matrixAndRange and 0x80) != 0
        val matrix: Int get() = matrixAndRange and 0x0f
    }

    data class Video(
        val seq: Int,
        val key: Boolean,
        val codec: Codec,
        val width: Int,
        val height: Int,
        val captureUs: Long,
        val colorHdr: ColorHdr? = null,
        val timing: FrameTiming? = null,
    )
    data class Audio(val seq: Int, val start: Boolean, val captureUs: Long)
    data class Shape(val width: Int, val height: Int, val hotX: Int, val hotY: Int)

    /**
     * 光标。`shape`：新的形状（RGBA 跟在头后面），存进 `slot` 并换成它；`cached`：换成 `slot` 里已有的形状；
     * 都没有表示形状没变。`inFrame`：光标已经画在画面里了，本地光标看设置（只在 `visible` 时有意义）
     */
    data class Cursor(
        val visible: Boolean,
        val shape: Shape?,
        val slot: Int = 0,
        val cached: Boolean = false,
        val inFrame: Boolean = false,
    )

    /** 头的长度（第 3 个字节）；不到 24、或者比包还长时为 0（不是合法的包） */
    fun headerLen(b: ByteArray): Int {
        if (b.size < HEADER) return 0
        val n = b[3].toInt() and 0xff
        return if (n >= HEADER && n <= b.size) n else 0
    }

    fun headerLen(b: ByteBuffer, len: Int): Int {
        if (len < HEADER || b.capacity() < len) return 0
        val n = b.get(3).toInt() and 0xff
        return if (n >= HEADER && n <= len) n else 0
    }

    /** 包的类型；头不完整时为 0 */
    fun kind(b: ByteArray): Int = if (headerLen(b) == 0) 0 else b[0].toInt() and 0xff

    fun kind(b: ByteBuffer, len: Int): Int = if (headerLen(b, len) == 0) 0 else b.get(0).toInt() and 0xff

    /** 负载从哪里开始（头的长度）；不是合法的包时是包的末尾（没有负载） */
    fun payload(b: ByteArray): Int = headerLen(b).takeIf { it > 0 } ?: b.size

    fun payload(b: ByteBuffer, len: Int): Int = headerLen(b, len).takeIf { it > 0 } ?: len

    private fun le(b: ByteArray): ByteBuffer = ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN)
    private fun leDup(b: ByteBuffer): ByteBuffer = b.duplicate().order(ByteOrder.LITTLE_ENDIAN)
    private fun ByteBuffer.u16(i: Int) = getShort(i).toInt() and 0xffff

    /** 画面包的序号（编码格式不认识时也要确认） */
    fun seq(b: ByteArray): Int = le(b).getInt(4)

    fun seq(b: ByteBuffer): Int = leDup(b).getInt(4)

    /** 画面包的头；编码格式不认识时为 null（和 Rust、桌面控制台一样丢掉这一帧，不猜成 H.264） */
    fun video(b: ByteArray): Video? {
        val hdrLen = headerLen(b)
        if (hdrLen == 0) return null
        val bb = le(b)
        val codec = Codec.fromId(b[2].toInt() and 0xff) ?: return null
        var colorHdr: ColorHdr? = null
        var timing: FrameTiming? = null
        var pos = HEADER
        while (pos + 2 <= hdrLen) {
            val extType = b[pos].toInt() and 0xff
            val extLen = b[pos + 1].toInt() and 0xff
            val valStart = pos + 2
            if (valStart + extLen > hdrLen) break
            if (extType == EXT_COLOR_HDR && extLen >= 12) {
                colorHdr = ColorHdr(
                    bitDepth = b[valStart].toInt() and 0xff,
                    primaries = b[valStart + 1].toInt() and 0xff,
                    transfer = b[valStart + 2].toInt() and 0xff,
                    matrixAndRange = b[valStart + 3].toInt() and 0xff,
                    maxCll = bb.u16(valStart + 4),
                    maxFall = bb.u16(valStart + 6),
                    maxMasteringNits = bb.u16(valStart + 8),
                    sdrWhiteNits = bb.u16(valStart + 10),
                )
            } else if (extType == EXT_TIMING && extLen == 16 && timing == null) {
                timing = FrameTiming(
                    frameId = bb.getInt(valStart),
                    encodeStartUs = bb.getInt(valStart + 4).toLong() and 0xffffffffL,
                    encodeEndUs = bb.getInt(valStart + 8).toLong() and 0xffffffffL,
                    sendUs = bb.getInt(valStart + 12).toLong() and 0xffffffffL,
                )
            }
            pos = valStart + extLen
        }
        return Video(
            seq = bb.getInt(4),
            key = b[1].toInt() and 1 != 0,
            codec = codec,
            width = bb.u16(8),
            height = bb.u16(10),
            captureUs = bb.getLong(16),
            colorHdr = colorHdr,
            timing = timing,
        )
    }

    fun video(b: ByteBuffer, len: Int): Video? {
        val hdrLen = headerLen(b, len)
        if (hdrLen == 0) return null
        val bb = leDup(b)
        val codec = Codec.fromId(bb.get(2).toInt() and 0xff) ?: return null
        var colorHdr: ColorHdr? = null
        var timing: FrameTiming? = null
        var pos = HEADER
        while (pos + 2 <= hdrLen) {
            val extType = bb.get(pos).toInt() and 0xff
            val extLen = bb.get(pos + 1).toInt() and 0xff
            val valStart = pos + 2
            if (valStart + extLen > hdrLen) break
            if (extType == EXT_COLOR_HDR && extLen >= 12) {
                colorHdr = ColorHdr(
                    bitDepth = bb.get(valStart).toInt() and 0xff,
                    primaries = bb.get(valStart + 1).toInt() and 0xff,
                    transfer = bb.get(valStart + 2).toInt() and 0xff,
                    matrixAndRange = bb.get(valStart + 3).toInt() and 0xff,
                    maxCll = bb.u16(valStart + 4),
                    maxFall = bb.u16(valStart + 6),
                    maxMasteringNits = bb.u16(valStart + 8),
                    sdrWhiteNits = bb.u16(valStart + 10),
                )
            } else if (extType == EXT_TIMING && extLen == 16 && timing == null) {
                timing = FrameTiming(
                    frameId = bb.getInt(valStart),
                    encodeStartUs = bb.getInt(valStart + 4).toLong() and 0xffffffffL,
                    encodeEndUs = bb.getInt(valStart + 8).toLong() and 0xffffffffL,
                    sendUs = bb.getInt(valStart + 12).toLong() and 0xffffffffL,
                )
            }
            pos = valStart + extLen
        }
        return Video(
            seq = bb.getInt(4),
            key = bb.get(1).toInt() and 1 != 0,
            codec = codec,
            width = bb.u16(8),
            height = bb.u16(10),
            captureUs = bb.getLong(16),
            colorHdr = colorHdr,
            timing = timing,
        )
    }

    fun audio(b: ByteArray): Audio {
        val bb = le(b)
        return Audio(seq = bb.getInt(4), start = b[1].toInt() and 1 != 0, captureUs = bb.getLong(16))
    }

    fun cursor(b: ByteArray): Cursor {
        val bb = le(b)
        val flags = b[1].toInt()
        val shape = if (flags and 2 != 0) Shape(bb.u16(8), bb.u16(10), bb.u16(12), bb.u16(14)) else null
        return Cursor(
            visible = flags and 1 != 0,
            shape = shape,
            slot = b[2].toInt() and 0xff,
            cached = flags and 4 != 0,
            inFrame = flags and 8 != 0,
        )
    }
}

/**
 * 发给 Rust 核心的命令（`Native.ctlCall`）：`connect` 加上和桌面版、网页版一样的会话命令
 * （Rust 的 `airhand_link::controller::Command`，JSON 以 `cmd` 区分）。画面的确认走 `Native.ctlAck`，不经过 JSON。
 */
object Commands {
    private fun cmd(name: String, sid: Int): JSONObject = JSONObject().put("cmd", name).put("sid", sid)

    /**
     * 控制码加上连接选项（Rust 的 `airhand_link::controller::ConnectOptions`，和桌面版、网页版一样）：
     * `resume`：之前连上时得到的重连凭证（十六进制，见 [Resume]）；`hostKey`：之前记下的对方公钥（只认它）；
     * `pairing`：配对码（对方要求配对时用户输入的）；`settings` / `audio`：开始时的画质和要不要声音（在端到端握手里
     * 交给对方，它一开始就按这个建编码器）；`privacy`：要不要防窥模式（重连时带上现在的开关，对方一开始就保持着，
     * 它的屏幕不会在重连的间隙露出来）
     */
    fun connect(
        code: String,
        resume: String?,
        settings: Quality,
        hostKey: String? = null,
        pairing: String? = null,
        audio: Boolean = false,
        privacy: Boolean = false,
        display: JSONObject? = null,
        muteHostAudio: Boolean = false,
        extend: VirtualDisplaySpec? = null,
        transferOnly: Boolean = false,
    ): JSONObject = options(resume, settings, hostKey, pairing, audio, privacy, display, muteHostAudio, extend, transferOnly).put("cmd", "connect").put("code", code)

    fun connectDirect(
        addr: String,
        resume: String?,
        settings: Quality,
        hostKey: String? = null,
        pairing: String? = null,
        audio: Boolean = false,
        privacy: Boolean = false,
        display: JSONObject? = null,
        muteHostAudio: Boolean = false,
        extend: VirtualDisplaySpec? = null,
        transferOnly: Boolean = false,
    ): JSONObject = options(resume, settings, hostKey, pairing, audio, privacy, display, muteHostAudio, extend, transferOnly).put("cmd", "connectDirect").put("addr", addr)

    fun discoverLan(timeoutMs: Int = 800, hints: List<String> = emptyList()): JSONObject =
        JSONObject().put("cmd", "discoverLan").put("timeoutMs", timeoutMs).apply {
            if (hints.isNotEmpty()) put("hints", JSONArray(hints))
        }

    /** 订阅已配对设备的实时在线状态（#372 DevicePresence；无有效重连凭证的条目跳过） */
    fun watchDevices(generation: Int, devices: List<Pair<Int, String>>): JSONObject {
        val arr = JSONArray()
        for ((code, resumeHex) in devices) {
            val resumeJson = Resume.toJson(resumeHex)
            if (resumeJson is JSONArray) {
                arr.put(JSONObject().put("code", code).put("resume", resumeJson))
            }
        }
        return JSONObject()
            .put("cmd", "watchDevices")
            .put("generation", generation)
            .put("devices", arr)
    }

    /** 连接选项（`ConnectOptions`） */
    fun options(
        resume: String?,
        settings: Quality,
        hostKey: String?,
        pairing: String?,
        audio: Boolean,
        privacy: Boolean,
        display: JSONObject? = null,
        muteHostAudio: Boolean = false,
        extend: VirtualDisplaySpec? = null,
        transferOnly: Boolean = false,
    ): JSONObject =
        JSONObject()
            .put("resume", Resume.toJson(resume))
            .put("hostKey", hostKey ?: JSONObject.NULL)
            .put("pairing", pairing ?: JSONObject.NULL)
            .put("settings", settings.toJson())
            .put("audio", audio)
            .put("privacy", privacy)
            .apply {
                if (display != null) put("display", display)
                if (muteHostAudio) put("muteHostAudio", true)
                if (extend != null) put("extend", extend.toJson())
                if (transferOnly) put("transferOnly", true)
            }

    /** 客户端显示参数（像素、DPI、刷新率、是否匹配控制端全屏），随握手预协商或运行中旋转/分屏重协商发送 */
    fun displaySpec(width: Int, height: Int, dpi: Int, refreshHz: Int, matchClient: Boolean = false): JSONObject =
        JSONObject()
            .put("width", width.coerceAtLeast(0))
            .put("height", height.coerceAtLeast(0))
            .put("dpi", dpi.coerceAtLeast(0))
            .put("refreshHz", refreshHz.coerceAtLeast(0))
            .apply { if (matchClient) put("matchClient", true) }

    /** 运行中重协商客户端显示参数（旋转/分屏/自适应分辨率开关），不销毁 Surface */
    fun displayPref(sid: Int, width: Int, height: Int, dpi: Int, refreshHz: Int, matchClient: Boolean = false): JSONObject =
        cmd("displayPref", sid).put("display", displaySpec(width, height, dpi, refreshHz, matchClient))

    fun input(sid: Int, events: JSONArray): JSONObject = cmd("input", sid).put("events", events)
    fun settings(sid: Int, q: Quality): JSONObject = cmd("settings", sid).put("settings", q.toJson())
    fun keyframe(sid: Int): JSONObject = cmd("keyframe", sid)
    fun display(sid: Int, index: Int): JSONObject = cmd("display", sid).put("index", index)
    fun audio(sid: Int, enabled: Boolean): JSONObject = cmd("audio", sid).put("enabled", enabled)
    fun muteHostAudio(sid: Int, muted: Boolean): JSONObject = cmd("muteHostAudio", sid).put("muted", muted)
    fun clipboardPolicy(sid: Int, text: Boolean, files: Boolean): JSONObject =
        cmd("clipboardPolicy", sid).put("text", text).put("files", files)

    /** 打开 / 关闭对方的防窥模式（对方说过它的状态之后才有用，见 [RemoteSession.setPrivacy]） */
    fun privacy(sid: Int, on: Boolean): JSONObject = cmd("privacy", sid).put("on", on)
    /** 开启 / 调整 / 关闭对方的扩展虚拟显示器（无线副屏，spec 为 null 时关闭） */
    fun extend(sid: Int, spec: VirtualDisplaySpec?): JSONObject =
        cmd("extend", sid).put("spec", spec?.toJson() ?: JSONObject.NULL)
    /** Windows 锁屏远程解锁：仅在被控端处于锁屏状态时由其本地注入 PIN / 登录密码 */
    fun unlock(sid: Int, secret: String, submit: Boolean = true, method: String = "auto"): JSONObject =
        cmd("unlock", sid).put("secret", secret).put("submit", submit).put("method", method)
    /** 远端电源控制（lock / sleep / restart / shutdown） */
    fun power(sid: Int, action: String): JSONObject = cmd("power", sid).put("action", action)
    /** 远端文件系统浏览 / 读写 / 预览请求 */
    fun fs(sid: Int, reqId: Int, req: JSONObject): JSONObject =
        cmd("fs", sid).put("reqId", reqId).put("req", req)
    /** 远端交互式终端控制（open / input / resize / close） */
    fun term(sid: Int, ctrl: JSONObject): JSONObject = cmd("term", sid).put("ctrl", ctrl)
    fun clipboard(sid: Int, text: String): JSONObject = cmd("clipboard", sid).put("text", text)
    fun filesBusy(sid: Int): JSONObject = cmd("filesBusy", sid)
    fun retryDirect(sid: Int): JSONObject = cmd("retryDirect", sid)
    fun networkChanged(sid: Int): JSONObject = cmd("networkChanged", sid)
    fun disconnect(sid: Int): JSONObject = cmd("disconnect", sid)
}

/** 重连凭证：Rust 那边是 16 个字节（JSON 数组），这里存成十六进制字符串（"我的设备"里） */
object Resume {
    fun toJson(hex: String?): Any {
        if (hex == null || hex.length != 32 || hex.all { it == '0' }) return JSONObject.NULL
        val a = JSONArray()
        for (i in 0 until 16) a.put(hex.substring(i * 2, i * 2 + 2).toIntOrNull(16) ?: return JSONObject.NULL)
        return a
    }

    fun fromJson(a: JSONArray?): String? {
        if (a == null || a.length() != 16) return null
        return (0 until 16).joinToString("") { "%02x".format(a.optInt(it) and 0xff) }
            .takeUnless { token -> token.all { it == '0' } }
    }
}
