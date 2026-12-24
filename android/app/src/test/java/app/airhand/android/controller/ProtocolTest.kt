package app.airhand.android.controller

import app.airhand.android.core.Codec
import app.airhand.android.core.ExtendState
import app.airhand.android.core.PrivacyState
import app.airhand.android.core.Quality
import app.airhand.android.core.SystemAction
import app.airhand.android.core.VirtualDisplaySpec
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * 和 Rust、桌面 / 网页控制台共用的协议样例（`crates/airhand-link/tests/protocol.json`，由 Rust 的测试生成）：
 * 媒体包按 [Media] 解析出来要和 Rust 打包时一样；[Input]、[Commands] 拼出来的 JSON 要和 Rust 认的一样。
 */
class ProtocolTest {
    private val repo = File(System.getProperty("airhand.repo") ?: "../..")
    private val fixture = JSONObject(repo.resolve("crates/airhand-link/tests/protocol.json").readText())

    private fun bytes(hex: String) = ByteArray(hex.length / 2) { hex.substring(it * 2, it * 2 + 2).toInt(16).toByte() }
    private fun hex(b: ByteArray, from: Int) = b.drop(from).joinToString("") { "%02x".format(it) }

    /** JSON 值相等（数字按数值比较：org.json 解析出来的类型不一定和拼的时候一样） */
    private fun same(a: Any?, b: Any?): Boolean = when {
        a is JSONObject && b is JSONObject -> a.keySet() == b.keySet() && a.keySet().all { same(a.get(it), b.get(it)) }
        a is JSONArray && b is JSONArray -> a.length() == b.length() && (0 until a.length()).all { same(a.get(it), b.get(it)) }
        a is Number && b is Number -> a.toDouble() == b.toDouble()
        else -> a == b
    }

    private fun assertSame(want: Any?, have: Any?) = assertTrue("want $want\nhave $have", same(want, have))

    @Test
    fun mediaPacketsParse() {
        val media = fixture.getJSONArray("media")
        assertTrue(media.length() >= 7)
        // 有一个包的头比 24 字节长（以后的版本加了字段）：负载从头里写的长度处开始
        assertTrue((0 until media.length()).any { Media.headerLen(bytes(media.getJSONObject(it).getString("hex"))) > Media.HEADER })
        for (i in 0 until media.length()) {
            val m = media.getJSONObject(i)
            val name = m.getString("name")
            val b = bytes(m.getString("hex"))
            assertEquals(name, m.getInt("kind"), Media.kind(b))
            assertEquals(name, m.getString("payload"), hex(b, Media.payload(b)))
            when (Media.kind(b)) {
                Media.VIDEO -> assertEquals(
                    name,
                    Media.Video(
                        m.getInt("seq"), m.getBoolean("key"), Codec.fromWire(m.getString("codec"))!!,
                        m.getInt("width"), m.getInt("height"), m.getLong("captureUs"),
                    ),
                    Media.video(b),
                )
                Media.AUDIO -> assertEquals(name, Media.Audio(m.getInt("seq"), m.getBoolean("start"), m.getLong("captureUs")), Media.audio(b))
                else -> {
                    val s = m.optJSONObject("shape")
                    val shape = s?.let { Media.Shape(it.getInt("width"), it.getInt("height"), it.getInt("hotX"), it.getInt("hotY")) }
                    assertEquals(
                        name,
                        Media.Cursor(
                            m.getBoolean("visible"), shape, m.getInt("slot"), m.getBoolean("cached"),
                            inFrame = m.getBoolean("inFrame"),
                        ),
                        Media.cursor(b),
                    )
                }
            }
        }
        assertEquals(0, Media.kind(ByteArray(10)))
        // 不认识的编码格式：不猜成 H.264
        val first = bytes(media.getJSONObject(0).getString("hex"))
        first[2] = 9
        assertEquals(null, Media.video(first))
        assertEquals(media.getJSONObject(0).getInt("seq"), Media.seq(first))
        // 头的长度不对（比 24 短、比包还长）：不是合法的包
        for (bad in listOf(23, 200)) {
            val p = bytes(media.getJSONObject(0).getString("hex"))
            p[3] = bad.toByte()
            assertEquals("头的长度 $bad", 0, Media.kind(p))
        }
    }

    @Test
    fun inputEventsMatchRust() {
        val want = fixture.getJSONArray("input")
        val have = listOf(
            Input.move(0.5f, 0.25f),
            Input.delta(-3, 7),
            Input.button(Input.RIGHT, true),
            Input.wheel(0, -120),
            Input.key("KeyA", false),
            Input.text("你好"),
            Input.releaseAll(),
            Input.touch(1, Input.DOWN, 0.25f, 0.75f),
            Input.system(SystemAction.BACK),
        )
        assertEquals(want.length(), have.size)
        for (i in have.indices) assertSame(want.get(i), have[i])
    }

    @Test
    fun commandsMatchRust() {
        val want = (0 until fixture.getJSONArray("commands").length()).map { fixture.getJSONArray("commands").getJSONObject(it) }
            .associateBy { it.getString("cmd") }
        val events = JSONArray().put(Input.delta(1, 2)).put(Input.releaseAll())
        assertSame(want["input"], Commands.input(3, events))
        assertSame(want["settings"], Commands.settings(3, Quality(60, 8000, 1080, true, Codec.H265)))
        assertSame(want["keyframe"], Commands.keyframe(3))
        assertSame(want["display"], Commands.display(3, 1))
        assertSame(want["audio"], Commands.audio(3, true))
        assertSame(want["clipboard"], Commands.clipboard(3, "hi"))
        assertSame(want["privacy"], Commands.privacy(3, true))
        assertSame(want["extend"], Commands.extend(3, VirtualDisplaySpec(1920, 1200, 60, false)))
        assertSame(want["disconnect"], Commands.disconnect(3))
        // Android 不用的：画面确认走 Native.ctlAck，剪贴板由自己同步，还不能把手机的麦克风交给对方，
        // 只看对方的一个显示器（同时看几个是 view），手机的剪贴板换成文字时不用撤回分享的文件（分享不是复制）
        assertEquals(
            setOf("ack", "clipboardSync", "clipboardCleared", "mic", "view"),
            want.keys - setOf("input", "settings", "keyframe", "display", "audio", "clipboard", "privacy", "extend", "disconnect"),
        )
    }

    /** 会话事件 `privacy` 的状态（Rust 的 `PrivacyState`，camelCase）；不认识的当作开不了 */
    @Test
    fun privacyStatesMatchRust() {
        assertEquals(
            listOf("unavailable", "notAllowed", "off", "starting", "on", "failed"),
            PrivacyState.entries.map { it.wire },
        )
        for (s in PrivacyState.entries) assertEquals(s, PrivacyState.fromWire(s.wire))
        assertEquals(PrivacyState.UNAVAILABLE, PrivacyState.fromWire("somethingNew"))
        assertEquals(PrivacyState.UNAVAILABLE, PrivacyState.fromWire(null))
        assertEquals(listOf(PrivacyState.STARTING, PrivacyState.ON), PrivacyState.entries.filter { it.active })
        assertEquals(
            listOf(PrivacyState.OFF, PrivacyState.STARTING, PrivacyState.ON, PrivacyState.FAILED),
            PrivacyState.entries.filter { it.usable },
        )
    }

    /** 会话事件 `extend` 的状态（Rust 的 `ExtendState`，camelCase）及屏幕比例匹配 */
    @Test
    fun extendStatesMatchRust() {
        assertEquals(
            listOf("unavailable", "notAllowed", "off", "starting", "on", "failed"),
            ExtendState.entries.map { it.wire },
        )
        for (s in ExtendState.entries) assertEquals(s, ExtendState.fromWire(s.wire))
        assertEquals(ExtendState.UNAVAILABLE, ExtendState.fromWire("somethingNew"))
        assertEquals(ExtendState.UNAVAILABLE, ExtendState.fromWire(null))
        assertEquals(listOf(ExtendState.STARTING, ExtendState.ON), ExtendState.entries.filter { it.active })
        assertEquals(
            listOf(ExtendState.OFF, ExtendState.STARTING, ExtendState.ON, ExtendState.FAILED),
            ExtendState.entries.filter { it.usable },
        )
        assertEquals(VirtualDisplaySpec(2560, 1600), VirtualDisplaySpec.matchScreen(2560, 1600))
        assertEquals(VirtualDisplaySpec(2560, 1600), VirtualDisplaySpec.matchScreen(3200, 2000))
        assertEquals(VirtualDisplaySpec(1200, 1920), VirtualDisplaySpec(1920, 1200).swapped())
    }

    /** connect：控制码加上连接选项（和桌面版、网页版一样的 ConnectOptions） */
    @Test
    fun connectOptionsMatchRust() {
        val want = fixture.getJSONObject("connectOptions")
        val resume = Resume.fromJson(want.getJSONArray("resume"))
        val ext = VirtualDisplaySpec(1920, 1200, 60, false)
        val have = Commands.options(resume, Quality(60, 8000, 1080, true, Codec.H265), "ab".repeat(32), "482913", audio = true, privacy = true, extend = ext)
        assertSame(want, have)
        val cmd = Commands.connect("123 456", resume, Quality(60, 8000, 1080, true, Codec.H265), "ab".repeat(32), "482913", audio = true, privacy = true, extend = ext)
        assertEquals("connect", cmd.getString("cmd"))
        assertEquals("123 456", cmd.getString("code"))
        assertSame(want, JSONObject(cmd.toString()).apply { remove("cmd"); remove("code") })
    }

    @Test
    fun movesCoalesceWithoutCrossingClicks() {
        val pending = ArrayList<Any>()
        for (e in listOf(
            Input.move(0.1f, 0.1f), Input.move(0.2f, 0.3f),
            Input.delta(1, 2), Input.delta(3, -1), Input.button(Input.RIGHT, false), Input.delta(1, 1),
        )) {
            Input.append(pending, e)
        }
        assertSame(
            JSONArray().put(Input.move(0.2f, 0.3f)).put(Input.delta(4, 1)).put(Input.button(Input.RIGHT, false)).put(Input.delta(1, 1)),
            JSONArray(pending),
        )
    }

    @Test
    fun resumeTokenRoundtrip() {
        val hex = "000102030405060708090a0b0c0d0eff"
        val json = Resume.toJson(hex) as JSONArray
        assertEquals(16, json.length())
        assertEquals(255, json.getInt(15))
        assertEquals(hex, Resume.fromJson(json))
        assertEquals(JSONObject.NULL, Resume.toJson(null))
        assertEquals(JSONObject.NULL, Resume.toJson("12"))
        assertNull(Resume.fromJson(JSONArray().put(1)))
        assertNull(Resume.fromJson(JSONArray(List(16) { 0 })))
        assertEquals(JSONObject.NULL, Resume.toJson("0".repeat(32)))
    }

    @Test
    fun colorHdrExtensionDecodesCleanly() {
        // 24B 定长头 + 14B EXT_COLOR_HDR TLV (type=2, len=12) + 3B 负载
        val b = ByteArray(24 + 14 + 3)
        b[0] = Media.VIDEO.toByte()
        b[1] = 1 // keyframe
        b[2] = Codec.H265.id.toByte()
        b[3] = (24 + 14).toByte()
        val bb = java.nio.ByteBuffer.wrap(b).order(java.nio.ByteOrder.LITTLE_ENDIAN)
        bb.putInt(4, 42)
        bb.putShort(8, 2560.toShort())
        bb.putShort(10, 1440.toShort())
        bb.putLong(16, 123456L)
        b[24] = Media.EXT_COLOR_HDR.toByte()
        b[25] = 12
        b[26] = 10 // bit_depth
        b[27] = 9  // BT.2020
        b[28] = 16 // ST.2084 PQ
        b[29] = 9  // BT.2020_NCL limited
        bb.putShort(30, 1000.toShort())
        bb.putShort(32, 400.toShort())
        bb.putShort(34, 1000.toShort())
        bb.putShort(36, 200.toShort())
        b[38] = 0xAA.toByte(); b[39] = 0xBB.toByte(); b[40] = 0xCC.toByte()

        val v = Media.video(b)!!
        assertEquals(42, v.seq)
        assertTrue(v.key)
        assertEquals(Codec.H265, v.codec)
        assertEquals(2560, v.width)
        assertEquals(1440, v.height)
        assertEquals(38, Media.payload(b))
        val hdr = v.colorHdr!!
        assertTrue(hdr.isHdr10)
        assertEquals(10, hdr.bitDepth)
        assertEquals(9, hdr.primaries)
        assertEquals(16, hdr.transfer)
        assertEquals(9, hdr.matrix)
        assertEquals(false, hdr.fullRange)
        assertEquals(1000, hdr.maxCll)
        assertEquals(400, hdr.maxFall)
        assertEquals(1000, hdr.maxMasteringNits)
        assertEquals(200, hdr.sdrWhiteNits)

        // Quality.hdr=false 不序列化 hdr 字段（向后兼容旧协议样例）；true 时才序列化
        assertTrue(!Quality(60, 8000, 1080, true, Codec.H265, hdr = false).toJson().has("hdr"))
        assertTrue(Quality(60, 8000, 1080, true, Codec.H265, hdr = true).toJson().getBoolean("hdr"))
    }

    @Test
    fun frameTimingExtensionAndPercentilesDecodeCleanly() {
        // 24B 定长头 + 18B EXT_TIMING TLV (type=3, len=16) + 2B 负载
        val b = ByteArray(24 + 18 + 2)
        b[0] = Media.VIDEO.toByte()
        b[1] = 1
        b[2] = Codec.H264.id.toByte()
        b[3] = (24 + 18).toByte()
        val bb = java.nio.ByteBuffer.wrap(b).order(java.nio.ByteOrder.LITTLE_ENDIAN)
        bb.putInt(4, 99)
        bb.putShort(8, 1920.toShort())
        bb.putShort(10, 1080.toShort())
        bb.putLong(16, 500_000L)
        b[24] = Media.EXT_TIMING.toByte()
        b[25] = 16
        bb.putInt(26, 777)
        bb.putInt(30, 1200)
        bb.putInt(34, 4800)
        bb.putInt(38, 5300)
        b[42] = 0x11
        b[43] = 0x22

        val v = Media.video(b)!!
        assertEquals(42, Media.payload(b))
        assertEquals(Media.FrameTiming(777, 1200L, 4800L, 5300L), v.timing)

        val w = PercentileWindow(100)
        for (i in 1..100) w.push(i.toFloat())
        val s = w.summary()!!
        assertTrue(kotlin.math.abs(s.p50 - 50f) <= 1f)
        assertTrue(kotlin.math.abs(s.p95 - 95f) <= 1f)
    }

    @Test
    fun displayPrefCommandAndConnectOptions() {
        val spec = Commands.displaySpec(2400, 1080, 440, 120)
        assertEquals(2400, spec.getInt("width"))
        assertEquals(1080, spec.getInt("height"))
        assertEquals(440, spec.getInt("dpi"))
        assertEquals(120, spec.getInt("refreshHz"))

        val cmd = Commands.displayPref(7, 1080, 2400, 440, 90)
        assertEquals("displayPref", cmd.getString("cmd"))
        assertEquals(7, cmd.getInt("sid"))
        assertEquals(1080, cmd.getJSONObject("display").getInt("width"))
        assertEquals(2400, cmd.getJSONObject("display").getInt("height"))

        // 不传 display 时不写入该键（向后兼容旧协议样例）
        val without = Commands.options(null, Quality(60, 8000, 1080, true, Codec.H265), null, null, audio = false, privacy = false)
        assertTrue(!without.has("display"))
        val withDisplay = Commands.options(null, Quality(60, 8000, 1080, true, Codec.H265), null, null, audio = false, privacy = false, display = spec)
        assertEquals(2400, withDisplay.getJSONObject("display").getInt("width"))
    }

    @Test
    fun unlockCommandMatchesRust() {
        val cmd = Commands.unlock(5, "123456", submit = true)
        assertEquals("unlock", cmd.getString("cmd"))
        assertEquals(5, cmd.getInt("sid"))
        assertEquals("123456", cmd.getString("secret"))
        assertEquals(true, cmd.getBoolean("submit"))
        assertEquals("auto", cmd.getString("method"))

        val noSubmit = Commands.unlock(9, "abcd", submit = false, method = "pin")
        assertEquals("unlock", noSubmit.getString("cmd"))
        assertEquals(9, noSubmit.getInt("sid"))
        assertEquals("abcd", noSubmit.getString("secret"))
        assertEquals(false, noSubmit.getBoolean("submit"))
        assertEquals("pin", noSubmit.getString("method"))
    }

    @Test
    fun transferOnlyAndFilesBusyCommand() {
        val q = Quality(60, 8000, 1080, true, Codec.H265)
        val defaultOpts = Commands.options(null, q, null, null, audio = false, privacy = false)
        assertTrue(!defaultOpts.has("transferOnly"))

        val transferOpts = Commands.options(null, q, null, null, audio = false, privacy = false, transferOnly = true)
        assertEquals(true, transferOpts.getBoolean("transferOnly"))

        val transferConn = Commands.connect("123456", null, q, transferOnly = true)
        assertEquals("connect", transferConn.getString("cmd"))
        assertEquals("123456", transferConn.getString("code"))
        assertEquals(true, transferConn.getBoolean("transferOnly"))

        val busyCmd = Commands.filesBusy(7)
        assertEquals("filesBusy", busyCmd.getString("cmd"))
        assertEquals(7, busyCmd.getInt("sid"))
    }
}
