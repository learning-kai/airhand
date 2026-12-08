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

    @Test
    fun resizePreservesContentAndUtf8StreamHandlesSplitChars() {
        val vt = VtScreen(cols = 60, rows = 20)
        for (i in 1..15) {
            vt.feed("line-$i\r\n")
        }
        vt.feed("PS C:\\Users\\demo> ")
        // 模拟软键盘弹出使终端行数从 20 缩小到 10：底部提示符和顶部历史都必须完整保留
        vt.resize(48, 10)
        assertEquals(48, vt.cols)
        assertEquals(10, vt.rows)
        val out = vt.plainText()
        assertTrue(out.contains("line-1"))
        assertTrue(out.contains("PS C:\\Users\\demo>"))

        val dec = Utf8StreamDecoder()
        val bytes = "─你好─".toByteArray(Charsets.UTF_8)
        val part1 = dec.decode(bytes.copyOfRange(0, 4)) // splits 3-byte '你'
        val part2 = dec.decode(bytes.copyOfRange(4, bytes.size))
        assertEquals("─你好─", part1 + part2)
    }

    @Test
    fun rendersBackgroundColorsInverseHighlightAndLiveCursor() {
        val vt = VtScreen(cols = 40, rows = 6)
        vt.feed("\u001B[42mBG\u001B[0m \u001B[7mSEL\u001B[27m ")
        val withoutCursor = vt.renderAnnotated(showCursor = false)
        assertEquals("BG SEL", withoutCursor.text)
        assertTrue(withoutCursor.spanStyles.any { it.item.background == androidx.compose.ui.graphics.Color(0xFF4ADE80) })

        // 开启实时光标指示后，末尾光标格以蓝色背景块显示
        val withCursor = vt.renderAnnotated(showCursor = true)
        assertEquals("BG SEL  ", withCursor.text)
        assertTrue(withCursor.spanStyles.any { it.item.background == androidx.compose.ui.graphics.Color(0xFF60A5FA) })

        // 应用隐藏光标 (?25l) 后不渲染伪光标
        vt.feed("\u001B[?25l")
        assertFalse(vt.cursorVisible)
        val hiddenCursor = vt.renderAnnotated(showCursor = true)
        assertEquals("BG SEL", hiddenCursor.text)
    }
}
