package app.airhand.android.ui.session

import android.view.KeyEvent
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

/** 软键盘的文字、粘滞修饰键、外接键盘的按键变成什么输入事件 */
class KeyboardControllerTest {
    private val sent = ArrayList<String>()
    private var swap = false
    private val kb = KeyboardController({ swap }) { events -> events.forEach { sent += describe(it) } }

    private fun describe(e: Any): String {
        if (e !is JSONObject) return e.toString()
        return when (e.optString("type")) {
            "key" -> "${e.getString("code")}${if (e.getBoolean("down")) "↓" else "↑"}"
            "text" -> "text:${e.getString("text")}"
            else -> e.toString()
        }
    }

    @Test
    fun plainTextIsSentAsText() {
        kb.text("你好 world")
        assertEquals(listOf("text:你好 world"), sent)
    }

    @Test
    fun newlinesBecomeEnter() {
        kb.text("ls\n")
        assertEquals(listOf("text:ls", "Enter↓", "Enter↑"), sent)
    }

    @Test
    fun stickyCtrlAppliesToTheNextCharacterOnly() {
        kb.toggle(KeyboardController.Mod.CTRL)
        kb.text("c")
        kb.text("c")
        assertEquals(listOf("ControlLeft↓", "KeyC↓", "KeyC↑", "ControlLeft↑", "text:c"), sent)
        assertEquals(KeyboardController.Sticky.OFF, kb.state(KeyboardController.Mod.CTRL))
    }

    @Test
    fun lockedModifierStays() {
        kb.toggle(KeyboardController.Mod.ALT)
        kb.toggle(KeyboardController.Mod.ALT)
        assertEquals(KeyboardController.Sticky.LOCK, kb.state(KeyboardController.Mod.ALT))
        kb.press("Tab")
        kb.press("Tab")
        assertEquals(listOf("AltLeft↓", "Tab↓", "Tab↑", "AltLeft↑", "AltLeft↓", "Tab↓", "Tab↑", "AltLeft↑"), sent)
        kb.toggle(KeyboardController.Mod.ALT)
        assertEquals(KeyboardController.Sticky.OFF, kb.state(KeyboardController.Mod.ALT))
    }

    @Test
    fun shiftedSymbolsUseShift() {
        kb.toggle(KeyboardController.Mod.CTRL)
        kb.text("?")
        assertEquals(listOf("ControlLeft↓", "ShiftLeft↓", "Slash↓", "Slash↑", "ShiftLeft↑", "ControlLeft↑"), sent)
    }

    // ───────────── 外接键盘 ─────────────

    @Test
    fun physicalKeysAreSentAsPressed() {
        kb.keyDown("ShiftLeft", KeyEvent.META_SHIFT_ON)
        kb.keyDown("KeyA", KeyEvent.META_SHIFT_ON)
        kb.keyDown("KeyA", KeyEvent.META_SHIFT_ON)
        kb.keyUp("KeyA")
        kb.keyUp("ShiftLeft")
        assertEquals(listOf("ShiftLeft↓", "KeyA↓", "KeyA↓", "KeyA↑", "ShiftLeft↑"), sent)
    }

    /** Ctrl 的按下被输入法或者系统拿走了，只能从 C 的 metaState 看出来：和 C 一起按一下，C 的抬起不再发 */
    @Test
    fun modifierMissedByTheAppIsAddedFromMetaState() {
        kb.keyDown("KeyC", KeyEvent.META_CTRL_ON)
        kb.keyUp("KeyC")
        assertEquals(listOf("ControlLeft↓", "KeyC↓", "KeyC↑", "ControlLeft↑"), sent)
    }

    @Test
    fun rightModifierCountsAsHeld() {
        kb.keyDown("ControlRight", KeyEvent.META_CTRL_ON)
        kb.keyDown("KeyC", KeyEvent.META_CTRL_ON)
        assertEquals(listOf("ControlRight↓", "KeyC↓"), sent)
    }

    @Test
    fun swapTurnsCtrlIntoCommandAndBack() {
        swap = true
        kb.keyDown("ControlLeft", KeyEvent.META_CTRL_ON)
        kb.keyDown("KeyC", KeyEvent.META_CTRL_ON)
        kb.keyUp("KeyC")
        kb.keyUp("ControlLeft")
        kb.keyDown("MetaRight", KeyEvent.META_META_ON)
        kb.keyUp("MetaRight")
        assertEquals(listOf("MetaLeft↓", "KeyC↓", "KeyC↑", "MetaLeft↑", "ControlRight↓", "ControlRight↑"), sent)
    }

    @Test
    fun swapAppliesToModifierMissedByTheApp() {
        swap = true
        kb.keyDown("KeyC", KeyEvent.META_CTRL_ON)
        kb.keyUp("KeyC")
        assertEquals(listOf("MetaLeft↓", "KeyC↓", "KeyC↑", "MetaLeft↑"), sent)
    }

    /** 按着时改了开关：松开的还是按下时发的那个，对方那边不会卡着 ⌘ */
    @Test
    fun releaseMatchesWhatWasPressed() {
        swap = true
        kb.keyDown("ControlLeft", KeyEvent.META_CTRL_ON)
        swap = false
        kb.keyUp("ControlLeft")
        assertEquals(listOf("MetaLeft↓", "MetaLeft↑"), sent)
    }

    /** 快捷键栏上的修饰键写的是什么就发什么，不跟着互换 */
    @Test
    fun stickyKeysAreNotSwapped() {
        swap = true
        kb.toggle(KeyboardController.Mod.META)
        kb.keyDown("KeyC")
        kb.keyUp("KeyC")
        kb.toggle(KeyboardController.Mod.CTRL)
        kb.text("c")
        assertEquals(
            listOf("MetaLeft↓", "KeyC↓", "KeyC↑", "MetaLeft↑", "ControlLeft↓", "KeyC↓", "KeyC↑", "ControlLeft↑"),
            sent,
        )
    }

    @Test
    fun stickyModifierAlreadyHeldIsNotPressedTwice() {
        kb.keyDown("ControlLeft", KeyEvent.META_CTRL_ON)
        kb.toggle(KeyboardController.Mod.CTRL)
        kb.keyDown("KeyC", KeyEvent.META_CTRL_ON)
        kb.keyUp("KeyC")
        assertEquals(listOf("ControlLeft↓", "KeyC↓", "KeyC↑"), sent)
        assertEquals(KeyboardController.Sticky.OFF, kb.state(KeyboardController.Mod.CTRL))
    }

    /** 窗口失去焦点：按着的都松开（后按的先松），之后才到的抬起不再发 */
    @Test
    fun releaseKeysLetsGoOfEverything() {
        swap = true
        kb.keyDown("ControlLeft", KeyEvent.META_CTRL_ON)
        kb.keyDown("KeyW", KeyEvent.META_CTRL_ON)
        kb.releaseKeys()
        kb.keyUp("KeyW")
        kb.keyUp("ControlLeft")
        assertEquals(listOf("MetaLeft↓", "KeyW↓", "KeyW↑", "MetaLeft↑"), sent)
    }

    // ───────────── 物理键盘 Esc 防误退 & 底层按键映射 ─────────────

    @Test
    fun physicalBackAndScanCodeEscMapToRemoteEscape() {
        var captureEsc = true
        val out = ArrayList<String>()
        val controller = KeyboardController(
            capturePhysicalEsc = { captureEsc },
        ) { events -> events.forEach { out += describe(it) } }

        assertEquals(true, controller.shouldInterceptPhysicalKey(1, KeyEvent.KEYCODE_BACK))
        assertEquals(true, controller.handleKey(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_BACK, scanCode = 1))
        assertEquals(true, controller.handleKey(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_BACK, scanCode = 1))
        assertEquals(listOf("Escape↓", "Escape↑"), out)

        // 关掉物理 Esc 拦截后不再截获返回键
        captureEsc = false
        out.clear()
        assertEquals(false, controller.shouldInterceptPhysicalKey(1, KeyEvent.KEYCODE_BACK))
        assertEquals(false, controller.handleKey(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_BACK, scanCode = 1))
        assertEquals(emptyList<String>(), out)
    }

    @Test
    fun remapRightAltToWinDoesNotLeakAltInCombos() {
        val out = ArrayList<String>()
        val rules = listOf(
            app.airhand.android.data.KeyRemapRule(
                keyCode = KeyEvent.KEYCODE_ALT_RIGHT,
                sourceLabel = "Right Alt",
                targets = listOf("MetaLeft"),
            ),
        )
        val controller = KeyboardController(
            keyRemaps = { rules },
        ) { events -> events.forEach { out += describe(it) } }

        // 按住 Right Alt (→ Win) + E：Android 会带 META_ALT_ON，不能把 AltLeft 泄漏出去
        assertEquals(
            true,
            controller.handleKey(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ALT_RIGHT, scanCode = 100, metaState = KeyEvent.META_ALT_ON),
        )
        assertEquals(true, controller.hasHeldShortcutModifier())
        assertEquals(
            true,
            controller.handleKey(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_E, scanCode = 18, metaState = KeyEvent.META_ALT_ON),
        )
        assertEquals(true, controller.handleKey(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_E, scanCode = 18))
        assertEquals(true, controller.handleKey(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ALT_RIGHT, scanCode = 100))
        assertEquals(false, controller.hasHeldShortcutModifier())
        assertEquals(listOf("MetaLeft↓", "KeyE↓", "KeyE↑", "MetaLeft↑"), out)
    }

    @Test
    fun remapModifierToNonModifierSuppressesOwnMetaBit() {
        val out = ArrayList<String>()
        val rules = listOf(
            app.airhand.android.data.KeyRemapRule(
                keyCode = KeyEvent.KEYCODE_ALT_RIGHT,
                targets = listOf("Escape"),
            ),
        )
        val controller = KeyboardController(
            keyRemaps = { rules },
        ) { events -> events.forEach { out += describe(it) } }

        assertEquals(
            true,
            controller.handleKey(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ALT_RIGHT, scanCode = 100, metaState = KeyEvent.META_ALT_ON),
        )
        assertEquals(true, controller.handleKey(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ALT_RIGHT, scanCode = 100))
        assertEquals(listOf("Escape↓", "Escape↑"), out)
    }

    @Test
    fun scanCodeTakesPriorityOverKeyCodeAndSupportsOneKeyCombo() {
        val out = ArrayList<String>()
        val rules = listOf(
            app.airhand.android.data.KeyRemapRule(
                keyCode = KeyEvent.KEYCODE_BACK,
                targets = listOf("Escape"),
            ),
            app.airhand.android.data.KeyRemapRule(
                scanCode = 158,
                keyCode = KeyEvent.KEYCODE_BACK,
                targets = listOf("MetaLeft", "KeyD"),
            ),
        )
        val controller = KeyboardController(
            keyRemaps = { rules },
        ) { events -> events.forEach { out += describe(it) } }

        // scanCode=158 优先命中一键组合键 Win+D，长按重复不刷屏，抬起仍消费不退出
        assertEquals(true, controller.handleKey(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_BACK, scanCode = 158, repeatCount = 0))
        assertEquals(true, controller.handleKey(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_BACK, scanCode = 158, repeatCount = 1))
        assertEquals(true, controller.handleKey(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_BACK, scanCode = 158))
        assertEquals(listOf("MetaLeft↓", "KeyD↓", "KeyD↑", "MetaLeft↑"), out)
    }

    @Test
    fun sendKeyFastPathRoutesSingleKeysDirectly() {
        val fast = ArrayList<String>()
        val batch = ArrayList<String>()
        val controller = KeyboardController(
            sendKey = { code, down -> fast += "$code${if (down) "↓" else "↑"}" },
        ) { events -> events.forEach { batch += describe(it) } }

        controller.keyDown("KeyA")
        controller.keyUp("KeyA")
        assertEquals(listOf("KeyA↓", "KeyA↑"), fast)
        assertEquals(emptyList<String>(), batch)

        // 漏掉修饰键按下时的补发组合键走 batch
        controller.keyDown("KeyC", KeyEvent.META_CTRL_ON)
        controller.keyUp("KeyC")
        assertEquals(listOf("ControlLeft↓", "KeyC↓", "KeyC↑", "ControlLeft↑"), batch)
    }
}
