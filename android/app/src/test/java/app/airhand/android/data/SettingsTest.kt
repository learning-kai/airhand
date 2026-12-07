package app.airhand.android.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SettingsTest {
    @Test
    fun showsOneCursorByDefaultIncludingAfterUpgrade() {
        assertFalse(Settings().localCursor)
        assertFalse(Settings.parse(JSONObject().put("localCursor", true)).localCursor)
        val on = Settings(localCursor = true)
        assertTrue(Settings.parse(on.toJson()).localCursor)
        assertEquals(on, Settings.parse(on.toJson()))
    }

    /** 外接鼠标滚轮与双指滑动偏好：默认值、范围校验与持久化 */
    @Test
    fun wheelPreferences() {
        val old = Settings.parse(JSONObject())
        assertFalse(old.reverseWheel)
        assertEquals(100, old.wheelSpeed)
        assertEquals(WheelMode.ADAPTIVE, old.wheelMode)
        assertFalse(old.smoothWheel)
        assertEquals(100, old.touchScrollSpeed)
        assertFalse(old.touchScrollFling)
        val custom = Settings(
            reverseWheel = true,
            wheelSpeed = 5,
            wheelMode = WheelMode.LINEAR,
            smoothWheel = true,
            touchScrollSpeed = 10,
            touchScrollFling = true,
        )
        assertEquals(custom, Settings.parse(custom.toJson()))
        assertEquals(100, Settings.parse(JSONObject().put("wheelSpeed", 0)).wheelSpeed)
        assertEquals(100, Settings.parse(JSONObject().put("touchScrollSpeed", 1)).touchScrollSpeed)
        // 双指滚动能设到按 dp 换算之前的速度（密度 3 的手机是 600%）
        assertEquals(600, Settings.parse(JSONObject().put("touchScrollSpeed", 600)).touchScrollSpeed)
    }

    /** 顶部状态浮窗和自动旋转的默认值与持久化 */
    @Test
    fun displayAndInteractionPreferences() {
        val def = Settings()
        assertFalse(def.showStats)
        assertTrue(def.autoRotate)
        val parsedEmpty = Settings.parse(JSONObject())
        assertFalse(parsedEmpty.showStats)
        assertTrue(parsedEmpty.autoRotate)
        val custom = Settings(showStats = true, autoRotate = false)
        assertEquals(custom, Settings.parse(custom.toJson()))
    }

    /** 物理 Esc 拦截与底层按键映射规则：默认值、持久化与匹配优先级 */
    @Test
    fun physicalKeyRemapsPersistence() {
        val def = Settings()
        assertTrue(def.capturePhysicalEsc)
        assertTrue(def.keyRemaps.isEmpty())
        assertTrue(Settings.parse(JSONObject()).capturePhysicalEsc)

        val rules = listOf(
            KeyRemapRule(scanCode = 58, keyCode = 115, sourceLabel = "CapsLock", targets = listOf("Escape")),
            KeyRemapRule(keyCode = 58, sourceLabel = "Right Alt", targets = listOf("MetaLeft")),
            KeyRemapRule(scanCode = 158, keyCode = 4, sourceLabel = "Back", targets = listOf("MetaLeft", "KeyD")),
        )
        val custom = Settings(capturePhysicalEsc = false, keyRemaps = rules, autoPrivacy = true)
        val parsed = Settings.parse(custom.toJson())
        assertFalse(parsed.capturePhysicalEsc)
        assertTrue(parsed.autoPrivacy)
        assertFalse(Settings().autoPrivacy)
        assertFalse(Settings.parse(JSONObject()).autoPrivacy)
        assertEquals(rules, parsed.keyRemaps)
        assertEquals(custom, parsed)
    }

    @Test
    fun trackpadAndHdrPreferences() {
        val def = Settings()
        assertTrue(def.threeFingerDrag)
        assertFalse(def.pinchRemoteZoom)
        assertTrue(def.twoFingerSwipeNav)
        assertFalse(def.dualEdgePin)
        assertEquals(100, def.trackpadSensitivity)
        assertFalse(def.hdr)
        val parsedEmpty = Settings.parse(JSONObject())
        assertTrue(parsedEmpty.threeFingerDrag)
        assertFalse(parsedEmpty.pinchRemoteZoom)
        assertEquals(100, parsedEmpty.trackpadSensitivity)
        assertFalse(parsedEmpty.hdr)

        val custom = Settings(
            threeFingerDrag = false,
            pinchRemoteZoom = true,
            twoFingerSwipeNav = false,
            dualEdgePin = true,
            trackpadSensitivity = 140,
            hdr = true,
            adaptiveResolution = true,
            phoneScale = ScaleMode.FILL,
            externalPointerToRemote = false,
            externalKeyboardToRemote = false,
        )
        assertTrue(def.externalPointerToRemote)
        assertTrue(def.externalKeyboardToRemote)
        assertTrue(parsedEmpty.externalPointerToRemote)
        assertTrue(parsedEmpty.externalKeyboardToRemote)
        val parsedCustom = Settings.parse(custom.toJson())
        assertFalse(parsedCustom.externalPointerToRemote)
        assertFalse(parsedCustom.externalKeyboardToRemote)
        assertEquals(custom, Settings.parse(custom.toJson()))
        assertFalse(Settings().adaptiveResolution)
        assertEquals(ScaleMode.FIT, Settings().phoneScale)
        assertEquals(ThemeMode.LIGHT, Settings().themeMode)
        assertEquals(ThemeMode.AUTO, Settings.parse(Settings(themeMode = ThemeMode.AUTO).toJson()).themeMode)
        assertEquals(ThemeMode.LIGHT, Settings.parse(Settings(themeMode = ThemeMode.LIGHT).toJson()).themeMode)
        assertEquals(ThemeMode.DARK, Settings.parse(Settings(themeMode = ThemeMode.DARK).toJson()).themeMode)
        assertEquals(100, Settings.parse(JSONObject().put("trackpadSensitivity", 999)).trackpadSensitivity)
        assertFalse(Settings().enableClipboardFileSync)
        assertFalse(Settings().enableTextLinkSend)
        assertFalse(Settings().enableClipboardSync)
        assertFalse(Settings().quickTransferBackground)
        assertEquals("", Settings().quickTransferTargetCode)
        val transferToggles = Settings(
            enableClipboardFileSync = true,
            enableTextLinkSend = true,
            enableClipboardSync = true,
            quickTransferBackground = true,
            quickTransferTargetCode = "123456",
        )
        val parsedToggles = Settings.parse(transferToggles.toJson())
        assertTrue(parsedToggles.enableClipboardFileSync)
        assertTrue(parsedToggles.enableTextLinkSend)
        assertTrue(parsedToggles.enableClipboardSync)
        assertTrue(parsedToggles.quickTransferBackground)
        assertEquals("123456", parsedToggles.quickTransferTargetCode)
    }
}
