package app.airhand.android.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class VtScreenTest {
    @Test
    fun rendersCursorPositionedTuiAndAltScreen() {
        val vt = VtScreen(cols = 40, rows = 6)
        vt.feed("PS C:\\Users\\demo> codex\r\n")
        assertFalse(vt.inAltScreen)
        assertTrue(vt.plainText().contains("codex"))

        // 进入备用屏并定位光标重绘 TUI
        vt.feed("\u001B[?1049h\u001B[1;1H\u001B[38;2;96;165;250mCodex CLI\u001B[0m\u001B[3;1H> Ask anything")
        assertTrue(vt.inAltScreen)
        val tui = vt.renderAnnotated()
        assertEquals("Codex CLI\n\n> Ask anything", tui.text)
        assertTrue(tui.spanStyles.isNotEmpty())

        // 退出备用屏恢复原命令行历史
        vt.feed("\u001B[?1049l")
        assertFalse(vt.inAltScreen)
        assertTrue(vt.plainText().contains("PS C:\\Users\\demo> codex"))
    }

    @Test
    fun handlesCarriageReturnProgressOverwriteAndEraseLine() {
        val vt = VtScreen(cols = 40, rows = 4)
        vt.feed("Downloading 10%\rDownloading 100%\u001B[K")
        assertEquals("Downloading 100%", vt.plainText())
    }
}
