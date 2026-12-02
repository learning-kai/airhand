package app.airhand.android.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SettingsTest {
    /** 拖动窗口时显示本地光标：默认打开（保存的设置里没有这一项也是打开），关掉之后记得住 */
    @Test
    fun localCursorIsOnByDefaultAndRemembered() {
        assertTrue(Settings().localCursor)
        assertTrue(Settings.parse(JSONObject().put("navKeys", false)).localCursor)
        val off = Settings(localCursor = false)
        assertFalse(Settings.parse(off.toJson()).localCursor)
        assertEquals(off, Settings.parse(off.toJson()))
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

    /** 顶部状态浮窗、自动旋转与双击浮标开关键盘：默认值与持久化 */
    @Test
    fun displayAndInteractionPreferences() {
        val def = Settings()
        assertFalse(def.showStats)
        assertTrue(def.autoRotate)
        assertFalse(def.doubleTapKeyboard)
        val parsedEmpty = Settings.parse(JSONObject())
        assertFalse(parsedEmpty.showStats)
        assertTrue(parsedEmpty.autoRotate)
        assertFalse(parsedEmpty.doubleTapKeyboard)
        val custom = Settings(showStats = true, autoRotate = false, doubleTapKeyboard = true)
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
            trackpadSensitivity = 140,
            hdr = true,
        )
        assertEquals(custom, Settings.parse(custom.toJson()))
        assertEquals(100, Settings.parse(JSONObject().put("trackpadSensitivity", 999)).trackpadSensitivity)
    }
}
