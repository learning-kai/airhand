package app.airhand.android.core

import app.airhand.android.ui.phone.validServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CodeTest {
    @Test
    fun recognizesMacAndIosPeerNamesBeforeConnecting() {
        assertEquals(OsKind.MAC, OsKind.of("Darwin 25 arm64"))
        assertEquals(OsKind.IOS, OsKind.of("iPadOS (Darwin)"))
        assertEquals(OsKind.WINDOWS, OsKind.of("Windows 11"))
    }

    @Test
    fun parse() {
        // 与 airhand_proto::parse_code 相同的规则
        assertEquals("123456", Code.parse("123 456"))
        assertEquals("123456", Code.parse("123-456"))
        assertNull(Code.parse("012345"))
        assertNull(Code.parse("12345"))
        assertNull(Code.parse("12345a"))
        assertEquals("123 456", Code.format("123456"))
    }

    @Test
    fun findInPastedText() {
        assertEquals("123456", Code.find("控制码：123 456"))
        assertEquals("987654", Code.find("Connect with code 987-654 please"))
        assertEquals("555123", Code.find("555123"))
        assertNull(Code.find("1234567"))
        assertNull(Code.find("call 012 345"))
        assertNull(Code.find(null))
    }

    @Test
    fun presets() {
        assertEquals(Preset.BALANCED, Preset.of("nope"))
        assertEquals(Preset.HD, Preset.match(Preset.HD.quality(Codec.AV1)))
        assertEquals(1080, Preset.SMOOTH.maxShort)
        assertEquals(Preset.ULTRA, Preset.match(Preset.ULTRA.quality(Codec.H265)))
        assertEquals(90, Preset.ULTRA.fps)
        assertEquals(60000, Preset.ULTRA.kbps)
        assertEquals(Preset.EXTREME, Preset.match(Preset.EXTREME.quality(Codec.H265)))
        assertEquals(120, Preset.EXTREME.fps)
        assertEquals(150000, Preset.EXTREME.kbps)
        assertTrue(Preset.EXTREME.adaptive)
        val extreme = Preset.EXTREME.quality(Codec.AV1)
        assertEquals(Preset.EXTREME, Preset.matchClarity(extreme.copy(kbps = 120_000)))
        assertEquals(Preset.EXTREME, Preset.matchClarity(extreme.copy(adaptive = false)))
        val q120 = Preset.NATIVE.qualityForFps(Codec.H265, 120)
        assertEquals(120, q120.fps)
        assertEquals(45_000, q120.kbps)
        assertEquals(0, q120.maxShort)
        assertEquals(Preset.NATIVE, Preset.matchClarity(q120))
        assertEquals(Preset.HD, Preset.matchClarity(Preset.HD.qualityForFps(Codec.H264, 90)))
        assertEquals(60, VirtualDisplaySpec.snapHz(60f))
        assertEquals(90, VirtualDisplaySpec.snapHz(90f))
        assertEquals(120, VirtualDisplaySpec.snapHz(119.88f))
        assertEquals(144, VirtualDisplaySpec.snapHz(143.98f))
        assertEquals(165, VirtualDisplaySpec.snapHz(165f))
        assertEquals(240, VirtualDisplaySpec.snapHz(240f))
        val smooth = Preset.SMOOTH.quality(Codec.H265)
        val fast = Preset.withFrameRate(smooth, 165)
        assertEquals(22_500, fast.kbps)
        assertEquals(smooth, Preset.withFrameRate(fast, 60))
        assertEquals(31_500, Preset.withFrameRate(smooth.copy(kbps = 31_500), 144).kbps)
        assertEquals(12_000, Preset.withFrameRate(smooth.copy(adaptive = false), 165).kbps)
        assertEquals(200_000, Preset.EXTREME.qualityForFps(Codec.H265, 240).kbps)
        assertTrue(Preset.EXTREME.qualityForFps(Codec.H265, 165).kbps > 150_000)
    }

    @Test
    fun monitorRotationKeepsTheSelectedResolutionAndRefreshRate() {
        val portrait = VirtualDisplaySpec.matchScreen(1152, 2560, 120)
        val landscape = portrait.adaptedTo(2560, 1152, true, true, false)
        assertEquals(VirtualDisplaySpec(2560, 1152, 120), landscape)
        assertEquals(portrait, landscape.adaptedTo(1152, 2560, true, true, false))
        val pinned = VirtualDisplaySpec(1920, 1200, 90, true)
        assertEquals(pinned.swapped(), pinned.adaptedTo(1152, 2560, false, true, false))
        assertEquals(pinned, pinned.adaptedTo(1152, 2560, false, false, false))
        assertEquals(pinned, pinned.adaptedTo(1152, 2560, false, true, true))
        assertEquals(pinned, pinned.adaptedTo(0, 0, true, true, false))
        assertEquals(VirtualDisplaySpec(480, 960), VirtualDisplaySpec.matchScreen(360, 720))
        assertEquals(VirtualDisplaySpec(2064, 3096), VirtualDisplaySpec.matchScreen(2064, 3096))
        assertTrue(VirtualDisplaySpec.validSide(3840))
        assertFalse(VirtualDisplaySpec.validSide(3839))
        assertFalse(VirtualDisplaySpec.validSide(420))
    }

    @Test
    fun monitorPresetsSurviveRefreshRateChanges() {
        for (preset in Preset.entries) {
            for (hz in VirtualDisplaySpec.REFRESH_RATES) {
                val q = preset.monitorQuality(Codec.H265, hz, hdr = true)
                assertEquals(preset, Preset.matchMonitor(q))
                assertEquals(if (preset.fps < 60) preset.fps else hz, q.fps)
                assertEquals(Codec.H265, q.codec)
                assertTrue(q.hdr)
                assertTrue(q.drawCursor)
                assertNull(Preset.matchMonitor(q.copy(kbps = q.kbps + 100)))
            }
        }
        val ultra60 = Preset.ULTRA.monitorQuality(Codec.H264, 60)
        assertEquals(60_000, ultra60.kbps)
        assertEquals(Preset.ULTRA, Preset.matchMonitor(ultra60))
        assertEquals(37_500, Preset.NATIVE.monitorQuality(Codec.AV1, 90).kbps)
    }

    @Test
    fun osKinds() {
        assertEquals(OsKind.ANDROID, OsKind.of("Android 14"))
        assertEquals(OsKind.WINDOWS, OsKind.of("Windows 11 Pro 24H2"))
        assertEquals(OsKind.MAC, OsKind.of("macOS 15.1"))
        assertEquals(OsKind.LINUX, OsKind.of("Ubuntu 24.04.1 LTS"))
        assertEquals(OsKind.UNKNOWN, OsKind.of(""))
    }

    @Test
    fun serverAddress() {
        assertTrue(validServer("relay.example.com:4433"))
        assertTrue(validServer(" 10.0.2.2:4433 "))
        assertTrue(validServer("[::1]:4433"))
        assertFalse(validServer("relay.example.com"))
        assertFalse(validServer("relay:99999"))
        assertFalse(validServer("::1:4433"))
        assertFalse(validServer(":4433"))
    }
}
