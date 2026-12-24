package app.airhand.android.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight

/**
 * 轻量级 VT100 / xterm-256color / 24-bit TrueColor 虚拟终端屏，
 * 支持普通命令行回滚历史（scrollback）以及 `codex` / `claude` / `vim` 等全屏 TUI 应用所需的
 * 光标定位（CUP/CUU/CUD/CUF/CUB/CHA）、清屏清行（ED/EL）、滚动区域、备用屏（?1049h/?1049l）与真彩渲染。
 */
class VtScreen(
    cols: Int = 84,
    rows: Int = 28,
    private val maxScrollback: Int = 1200,
) {
    var cols: Int = cols.coerceIn(32, 240)
        private set
    var rows: Int = rows.coerceIn(8, 100)
        private set

    private class Cell(
        var ch: Char = ' ',
        var fg: Int = 0, // 0 表示默认前景色，否则 ARGB
        var bg: Int = 0, // 0 表示默认背景色，否则 ARGB
        var bold: Boolean = false,
        var dim: Boolean = false,
    )

    private fun blankLine(width: Int = cols): Array<Cell> = Array(width) { Cell() }

    private var grid: Array<Array<Cell>> = Array(this.rows) { blankLine(this.cols) }
    private val scrollback = ArrayDeque<Array<Cell>>(maxScrollback)
    private var altGrid: Array<Array<Cell>>? = null
    private var savedMainGrid: Array<Array<Cell>>? = null
    private var savedMainCursorRow = 0
    private var savedMainCursorCol = 0
    var inAltScreen: Boolean = false
        private set
    var cursorVisible: Boolean = true
        private set

    val scrollbackSize: Int
        get() = scrollback.size

    private var curRow = 0
    private var curCol = 0
    private var savedRow = 0
    private var savedCol = 0
    private var scrollTop = 0
    private var scrollBottom = this.rows - 1
    private var pendingWrap = false

    private var curFg = 0
    private var curBg = 0
    private var curBold = false
    private var curDim = false
    private var curInverse = false

    private enum class ParseState { TEXT, ESC, CSI, OSC, OSC_ESC }
    private var state = ParseState.TEXT
    private val csiBuf = StringBuilder()

    fun resize(newCols: Int, newRows: Int) {
        val tc = newCols.coerceIn(32, 240)
        val tr = newRows.coerceIn(8, 100)
        if (tc == cols && tr == rows) return
        // 普通模式下窗口变矮（如手机弹出软键盘）时，把顶部多余行滚入 scrollback，保住底部当前提示符与光标行
        var rowOffset = 0
        if (!inAltScreen && tr < rows && curRow >= tr) {
            rowOffset = curRow - (tr - 1)
            for (r in 0 until rowOffset) {
                if (r < grid.size) {
                    scrollback.addLast(grid[r])
                    while (scrollback.size > maxScrollback) scrollback.removeFirst()
                }
            }
        }
        val next = Array(tr) { r ->
            val srcRow = r + rowOffset
            Array(tc) { c ->
                if (srcRow < grid.size && c < grid[srcRow].size) grid[srcRow][c] else Cell()
            }
        }
        grid = next
        altGrid = null
        if (savedMainGrid != null) {
            val prevMain = savedMainGrid!!
            savedMainGrid = Array(tr) { r ->
                Array(tc) { c ->
                    if (r < prevMain.size && c < prevMain[r].size) prevMain[r][c] else Cell()
                }
            }
        }
        cols = tc
        rows = tr
        scrollTop = 0
        scrollBottom = tr - 1
        curRow = (curRow - rowOffset).coerceIn(0, tr - 1)
        curCol = curCol.coerceIn(0, tc - 1)
        savedRow = savedRow.coerceIn(0, tr - 1)
        savedCol = savedCol.coerceIn(0, tc - 1)
        pendingWrap = false
    }

    fun clear() {
        grid = Array(rows) { blankLine() }
        scrollback.clear()
        curRow = 0
        curCol = 0
        scrollTop = 0
        scrollBottom = rows - 1
        pendingWrap = false
    }

    fun feed(text: String) {
        for (ch in text) {
            processChar(ch)
        }
    }

    private fun processChar(ch: Char) {
        when (state) {
            ParseState.TEXT -> when (ch) {
                '\u001B' -> state = ParseState.ESC
                '\r' -> {
                    curCol = 0
                    pendingWrap = false
                }
                '\n' -> lineFeed()
                '\b' -> {
                    pendingWrap = false
                    if (curCol > 0) curCol--
                }
                '\t' -> {
                    pendingWrap = false
                    val next = ((curCol / 8) + 1) * 8
                    curCol = next.coerceAtMost(cols - 1)
                }
                '\u0007', '\u0000' -> Unit
                else -> {
                    if (ch >= ' ') putChar(ch)
                }
            }

            ParseState.ESC -> when (ch) {
                '[' -> {
                    csiBuf.clear()
                    state = ParseState.CSI
                }
                ']' -> state = ParseState.OSC
                '7' -> {
                    savedRow = curRow
                    savedCol = curCol
                    state = ParseState.TEXT
                }
                '8' -> {
                    curRow = savedRow.coerceIn(0, rows - 1)
                    curCol = savedCol.coerceIn(0, cols - 1)
                    pendingWrap = false
                    state = ParseState.TEXT
                }
                'M' -> {
                    reverseIndex()
                    state = ParseState.TEXT
                }
                'c' -> {
                    clear()
                    resetAttrs()
                    state = ParseState.TEXT
                }
                '(', ')', '*', '+' -> {
                    // 字符集切换占额外一字节，忽略
                    state = ParseState.TEXT
                }
                else -> state = ParseState.TEXT
            }

            ParseState.CSI -> {
                if (ch in '@'..'~') {
                    handleCsi(csiBuf.toString(), ch)
                    state = ParseState.TEXT
                } else {
                    if (csiBuf.length < 64) csiBuf.append(ch)
                }
            }

            ParseState.OSC -> when (ch) {
                '\u0007' -> state = ParseState.TEXT
                '\u001B' -> state = ParseState.OSC_ESC
                else -> Unit
            }

            ParseState.OSC_ESC -> {
                state = ParseState.TEXT
            }
        }
    }

    private fun putChar(ch: Char) {
        if (pendingWrap) {
            curCol = 0
            lineFeed()
            pendingWrap = false
        }
        val cell = grid[curRow][curCol]
        cell.ch = ch
        if (curInverse) {
            cell.fg = if (curBg != 0) curBg else 0xFF0D1117.toInt()
            cell.bg = if (curFg != 0) curFg else 0xFFE6EDF3.toInt()
        } else {
            cell.fg = curFg
            cell.bg = curBg
        }
        cell.bold = curBold
        cell.dim = curDim
        if (curCol >= cols - 1) {
            pendingWrap = true
        } else {
            curCol++
        }
    }

    private fun lineFeed() {
        pendingWrap = false
        if (curRow == scrollBottom) {
            scrollUp(1)
        } else if (curRow < rows - 1) {
            curRow++
        }
    }

    private fun reverseIndex() {
        pendingWrap = false
        if (curRow == scrollTop) {
            scrollDown(1)
        } else if (curRow > 0) {
            curRow--
        }
    }

    private fun scrollUp(count: Int) {
        val n = count.coerceIn(1, (scrollBottom - scrollTop + 1).coerceAtLeast(1))
        repeat(n) {
            if (!inAltScreen && scrollTop == 0 && scrollBottom == rows - 1) {
                scrollback.addLast(grid[0])
                while (scrollback.size > maxScrollback) scrollback.removeFirst()
            }
            for (r in scrollTop until scrollBottom) {
                grid[r] = grid[r + 1]
            }
            grid[scrollBottom] = blankLine()
        }
    }

    private fun scrollDown(count: Int) {
        val n = count.coerceIn(1, (scrollBottom - scrollTop + 1).coerceAtLeast(1))
        repeat(n) {
            for (r in scrollBottom downTo scrollTop + 1) {
                grid[r] = grid[r - 1]
            }
            grid[scrollTop] = blankLine()
        }
    }

    private fun resetAttrs() {
        curFg = 0
        curBg = 0
        curBold = false
        curDim = false
        curInverse = false
    }

    private fun parseParams(raw: String): List<Int> {
        if (raw.isEmpty()) return emptyList()
        return raw.split(';').map { it.toIntOrNull() ?: 0 }
    }

    private fun handleCsi(rawParams: String, cmd: Char) {
        if (rawParams.startsWith("?")) {
            handlePrivateMode(rawParams.substring(1), cmd)
            return
        }
        if (rawParams.startsWith(">") || rawParams.startsWith("!") || rawParams.startsWith("=")) {
            return
        }
        val params = parseParams(rawParams)
        fun p(idx: Int, def: Int): Int = params.getOrNull(idx)?.takeIf { it > 0 } ?: def
        fun p0(idx: Int, def: Int): Int = params.getOrNull(idx) ?: def

        when (cmd) {
            'A' -> {
                curRow = (curRow - p(0, 1)).coerceAtLeast(scrollTop)
                pendingWrap = false
            }
            'B', 'e' -> {
                curRow = (curRow + p(0, 1)).coerceAtMost(scrollBottom)
                pendingWrap = false
            }
            'C', 'a' -> {
                curCol = (curCol + p(0, 1)).coerceAtMost(cols - 1)
                pendingWrap = false
            }
            'D' -> {
                curCol = (curCol - p(0, 1)).coerceAtLeast(0)
                pendingWrap = false
            }
            'E' -> {
                curRow = (curRow + p(0, 1)).coerceAtMost(scrollBottom)
                curCol = 0
                pendingWrap = false
            }
            'F' -> {
                curRow = (curRow - p(0, 1)).coerceAtLeast(scrollTop)
                curCol = 0
                pendingWrap = false
            }
            'G', '`' -> {
                curCol = (p(0, 1) - 1).coerceIn(0, cols - 1)
                pendingWrap = false
            }
            'd' -> {
                curRow = (p(0, 1) - 1).coerceIn(0, rows - 1)
                pendingWrap = false
            }
            'H', 'f' -> {
                curRow = (p(0, 1) - 1).coerceIn(0, rows - 1)
                curCol = (p(1, 1) - 1).coerceIn(0, cols - 1)
                pendingWrap = false
            }
            'J' -> eraseDisplay(p0(0, 0))
            'K' -> eraseLine(p0(0, 0))
            'L' -> {
                val n = p(0, 1)
                if (curRow in scrollTop..scrollBottom) {
                    repeat(n.coerceAtMost(scrollBottom - curRow + 1)) {
                        for (r in scrollBottom downTo curRow + 1) grid[r] = grid[r - 1]
                        grid[curRow] = blankLine()
                    }
                }
            }
            'M' -> {
                val n = p(0, 1)
                if (curRow in scrollTop..scrollBottom) {
                    repeat(n.coerceAtMost(scrollBottom - curRow + 1)) {
                        for (r in curRow until scrollBottom) grid[r] = grid[r + 1]
                        grid[scrollBottom] = blankLine()
                    }
                }
            }
            'P' -> {
                val n = p(0, 1).coerceAtMost(cols - curCol)
                val line = grid[curRow]
                for (c in curCol until cols - n) line[c] = line[c + n]
                for (c in cols - n until cols) line[c] = Cell()
            }
            '@' -> {
                val n = p(0, 1).coerceAtMost(cols - curCol)
                val line = grid[curRow]
                for (c in cols - 1 downTo curCol + n) line[c] = line[c - n]
                for (c in curCol until (curCol + n).coerceAtMost(cols)) line[c] = Cell()
            }
            'X' -> {
                val n = p(0, 1).coerceAtMost(cols - curCol)
                val line = grid[curRow]
                for (c in curCol until (curCol + n).coerceAtMost(cols)) line[c] = Cell()
            }
            'S' -> scrollUp(p(0, 1))
            'T' -> scrollDown(p(0, 1))
            'r' -> {
                val top = (p(0, 1) - 1).coerceIn(0, rows - 1)
                val bot = (p(1, rows) - 1).coerceIn(top, rows - 1)
                scrollTop = top
                scrollBottom = bot
                curRow = 0
                curCol = 0
                pendingWrap = false
            }
            's' -> {
                savedRow = curRow
                savedCol = curCol
            }
            'u' -> {
                curRow = savedRow.coerceIn(0, rows - 1)
                curCol = savedCol.coerceIn(0, cols - 1)
                pendingWrap = false
            }
            'm' -> handleSgr(if (params.isEmpty()) listOf(0) else params)
            else -> Unit
        }
    }

    private fun handlePrivateMode(raw: String, cmd: Char) {
        if (cmd != 'h' && cmd != 'l') return
        val enable = cmd == 'h'
        for (mode in parseParams(raw)) {
            when (mode) {
                25 -> cursorVisible = enable
                1049, 1047, 47 -> {
                    if (enable && !inAltScreen) {
                        savedMainGrid = grid
                        savedMainCursorRow = curRow
                        savedMainCursorCol = curCol
                        grid = altGrid ?: Array(rows) { blankLine() }
                        for (r in 0 until rows) grid[r] = blankLine()
                        curRow = 0
                        curCol = 0
                        scrollTop = 0
                        scrollBottom = rows - 1
                        pendingWrap = false
                        inAltScreen = true
                    } else if (!enable && inAltScreen) {
                        altGrid = grid
                        grid = savedMainGrid ?: Array(rows) { blankLine() }
                        savedMainGrid = null
                        curRow = savedMainCursorRow.coerceIn(0, rows - 1)
                        curCol = savedMainCursorCol.coerceIn(0, cols - 1)
                        scrollTop = 0
                        scrollBottom = rows - 1
                        pendingWrap = false
                        inAltScreen = false
                    }
                }
            }
        }
    }

    private fun eraseDisplay(mode: Int) {
        when (mode) {
            0 -> {
                eraseLine(0)
                for (r in curRow + 1 until rows) grid[r] = blankLine()
            }
            1 -> {
                for (r in 0 until curRow) grid[r] = blankLine()
                eraseLine(1)
            }
            2, 3 -> {
                for (r in 0 until rows) grid[r] = blankLine()
                if (mode == 3) scrollback.clear()
            }
        }
    }

    private fun eraseLine(mode: Int) {
        val line = grid[curRow]
        when (mode) {
            0 -> for (c in curCol until cols) line[c] = Cell()
            1 -> for (c in 0..curCol.coerceAtMost(cols - 1)) line[c] = Cell()
            2 -> for (c in 0 until cols) line[c] = Cell()
        }
    }

    private fun handleSgr(params: List<Int>) {
        var i = 0
        while (i < params.size) {
            when (val code = params[i]) {
                0 -> resetAttrs()
                1 -> curBold = true
                2 -> curDim = true
                7 -> curInverse = true
                22 -> {
                    curBold = false
                    curDim = false
                }
                27 -> curInverse = false
                39 -> curFg = 0
                in 30..37 -> curFg = ANSI_16_ARGB[code - 30]
                in 90..97 -> curFg = ANSI_16_ARGB[code - 90 + 8]
                49 -> curBg = 0
                in 40..47 -> curBg = ANSI_16_ARGB[code - 40]
                in 100..107 -> curBg = ANSI_16_ARGB[code - 100 + 8]
                38 -> {
                    val mode = params.getOrNull(i + 1)
                    if (mode == 5 && i + 2 < params.size) {
                        curFg = xterm256ToArgb(params[i + 2])
                        i += 2
                    } else if (mode == 2 && i + 4 < params.size) {
                        val r = params[i + 2].coerceIn(0, 255)
                        val g = params[i + 3].coerceIn(0, 255)
                        val b = params[i + 4].coerceIn(0, 255)
                        curFg = (0xFF shl 24) or (r shl 16) or (g shl 8) or b
                        i += 4
                    }
                }
                48 -> {
                    val mode = params.getOrNull(i + 1)
                    if (mode == 5 && i + 2 < params.size) {
                        curBg = xterm256ToArgb(params[i + 2])
                        i += 2
                    } else if (mode == 2 && i + 4 < params.size) {
                        val r = params[i + 2].coerceIn(0, 255)
                        val g = params[i + 3].coerceIn(0, 255)
                        val b = params[i + 4].coerceIn(0, 255)
                        curBg = (0xFF shl 24) or (r shl 16) or (g shl 8) or b
                        i += 4
                    }
                }
            }
            i++
        }
    }

    /** 渲染当前完整可视缓冲（普通模式下含回滚历史；备用屏模式下渲染精确 2D TUI 画面）。 */
    fun renderAnnotated(showCursor: Boolean = false, darkTheme: Boolean = true): AnnotatedString {
        val drawCursor = showCursor && cursorVisible
        val allLines = ArrayList<Array<Cell>>(if (inAltScreen) rows else scrollback.size + rows)
        val scrollOffset = if (inAltScreen) 0 else scrollback.size
        if (!inAltScreen) {
            allLines.addAll(scrollback)
        }
        // 找到最后一个非空行（避免满屏尾部空行）
        var lastNonEmpty = -1
        for (r in rows - 1 downTo 0) {
            if (grid[r].any { it.ch != ' ' || it.bg != 0 } || ((inAltScreen || drawCursor) && r == curRow)) {
                lastNonEmpty = r
                break
            }
        }
        val limit = if (inAltScreen) (lastNonEmpty + 1).coerceAtLeast(1) else (lastNonEmpty + 1)
        for (r in 0 until limit) {
            allLines.add(grid[r])
        }
        val cursorLineIdx = scrollOffset + curRow

        return buildAnnotatedString {
            for (lineIdx in allLines.indices) {
                val line = allLines[lineIdx]
                val isCursorLine = drawCursor && lineIdx == cursorLineIdx
                var end = line.size - 1
                while (end >= 0 && line[end].ch == ' ' && line[end].bg == 0) end--
                if (isCursorLine) {
                    end = maxOf(end, curCol.coerceAtMost(line.size - 1))
                }

                var runStart = length
                var runFg = 0
                var runBg = 0
                var runBold = false
                var runDim = false
                var hasRun = false

                fun flushRun() {
                    if (!hasRun || length == runStart) return
                    val color = when {
                        runFg != 0 -> Color(if (darkTheme) runFg else mapAnsiColorForLight(runFg, isBg = false))
                            .let { if (runDim) it.copy(alpha = 0.65f) else it }
                        runDim -> if (darkTheme) Color(0xFF8B949E) else Color(0xFF64748B)
                        else -> Color.Unspecified
                    }
                    val bgColor = if (runBg != 0) {
                        Color(if (darkTheme) runBg else mapAnsiColorForLight(runBg, isBg = true))
                    } else {
                        Color.Unspecified
                    }
                    if (color != Color.Unspecified || bgColor != Color.Unspecified || runBold) {
                        addStyle(
                            SpanStyle(
                                color = color,
                                background = bgColor,
                                fontWeight = if (runBold) FontWeight.SemiBold else null,
                            ),
                            runStart,
                            length,
                        )
                    }
                }

                for (c in 0..end) {
                    val cell = line[c]
                    val isCursorCell = isCursorLine && c == curCol
                    val effFg = if (isCursorCell) {
                        if (darkTheme) 0xFF0D1117.toInt() else 0xFFFFFFFF.toInt()
                    } else {
                        cell.fg
                    }
                    val effBg = if (isCursorCell) {
                        if (darkTheme) 0xFF60A5FA.toInt() else 0xFF2563EB.toInt()
                    } else {
                        cell.bg
                    }
                    val effBold = if (isCursorCell) true else cell.bold
                    val effDim = if (isCursorCell) false else cell.dim
                    if (!hasRun || effFg != runFg || effBg != runBg || effBold != runBold || effDim != runDim) {
                        flushRun()
                        runStart = length
                        runFg = effFg
                        runBg = effBg
                        runBold = effBold
                        runDim = effDim
                        hasRun = true
                    }
                    append(cell.ch)
                }
                flushRun()
                if (lineIdx < allLines.lastIndex) append('\n')
            }
        }
    }

    fun plainText(): String = renderAnnotated(showCursor = false).text
}

private val ANSI_16_ARGB = intArrayOf(
    0xFF6B7280.toInt(), // 30 black/gray
    0xFFF87171.toInt(), // 31 red
    0xFF4ADE80.toInt(), // 32 green
    0xFFFACC15.toInt(), // 33 yellow
    0xFF60A5FA.toInt(), // 34 blue
    0xFFC084FC.toInt(), // 35 magenta
    0xFF22D3EE.toInt(), // 36 cyan
    0xFFE5E7EB.toInt(), // 37 white
    0xFF9CA3AF.toInt(), // 90 bright black
    0xFFFCA5A5.toInt(), // 91 bright red
    0xFF86EFAC.toInt(), // 92 bright green
    0xFFFDE047.toInt(), // 93 bright yellow
    0xFF93C5FD.toInt(), // 94 bright blue
    0xFFD8B4FE.toInt(), // 95 bright magenta
    0xFF67E8F9.toInt(), // 96 bright cyan
    0xFFFFFFFF.toInt(), // 97 bright white
)

private val ANSI_16_LIGHT_ARGB = intArrayOf(
    0xFF334155.toInt(), // 30 black/gray
    0xFFDC2626.toInt(), // 31 red
    0xFF15803D.toInt(), // 32 green
    0xFFB45309.toInt(), // 33 yellow/amber
    0xFF1D4ED8.toInt(), // 34 blue
    0xFF7E22CE.toInt(), // 35 magenta
    0xFF0E7490.toInt(), // 36 cyan
    0xFF1E293B.toInt(), // 37 white -> dark slate on light bg
    0xFF64748B.toInt(), // 90 bright black
    0xFFEF4444.toInt(), // 91 bright red
    0xFF16A34A.toInt(), // 92 bright green
    0xFFD97706.toInt(), // 93 bright yellow
    0xFF2563EB.toInt(), // 94 bright blue
    0xFF9333EA.toInt(), // 95 bright magenta
    0xFF0891B2.toInt(), // 96 bright cyan
    0xFF0F172A.toInt(), // 97 bright white -> deep ink on light bg
)

private fun mapAnsiColorForLight(argb: Int, isBg: Boolean): Int {
    if (argb == 0xFF0D1117.toInt()) return if (isBg) 0xFF0F172A.toInt() else 0xFFFFFFFF.toInt()
    if (argb == 0xFFE6EDF3.toInt()) return if (isBg) 0xFF0F172A.toInt() else 0xFF0F172A.toInt()
    for (i in ANSI_16_ARGB.indices) {
        if (ANSI_16_ARGB[i] == argb) {
            return if (isBg) argb else ANSI_16_LIGHT_ARGB[i]
        }
    }
    return argb
}

private fun xterm256ToArgb(idx: Int): Int {
    val n = idx.coerceIn(0, 255)
    if (n < 16) return ANSI_16_ARGB[n]
    if (n < 232) {
        val v = n - 16
        val levels = intArrayOf(0, 95, 135, 175, 215, 255)
        val r = levels[v / 36]
        val g = levels[(v / 6) % 6]
        val b = levels[v % 6]
        return (0xFF shl 24) or (r shl 16) or (g shl 8) or b
    }
    val gray = 8 + (n - 232) * 10
    return (0xFF shl 24) or (gray shl 16) or (gray shl 8) or gray
}

/**
 * 流式 UTF-8 解码器：自动缓存被网络分片截断的多字节 UTF-8 尾字节（如中文、制表符、Codex 盲文字符），
 * 防止跨分片出现乱码替换符。
 */
class Utf8StreamDecoder {
    private var pending = ByteArray(0)

    fun reset() {
        pending = ByteArray(0)
    }

    fun decode(chunk: ByteArray): String {
        if (chunk.isEmpty()) return ""
        val combined = if (pending.isEmpty()) chunk else pending + chunk
        val completeLen = completeUtf8PrefixLen(combined)
        pending = if (completeLen < combined.size) {
            combined.copyOfRange(completeLen, combined.size)
        } else {
            ByteArray(0)
        }
        return if (completeLen > 0) String(combined, 0, completeLen, Charsets.UTF_8) else ""
    }

    private fun completeUtf8PrefixLen(bytes: ByteArray): Int {
        val n = bytes.size
        if (n == 0) return 0
        // 从末尾向前最多检查 3 个字节，寻找未闭合的多字节起始字节
        val startCheck = (n - 3).coerceAtLeast(0)
        for (i in n - 1 downTo startCheck) {
            val b = bytes[i].toInt() and 0xFF
            if ((b and 0x80) == 0) return n // ASCII 结尾，完整
            if ((b and 0xC0) != 0x80) {
                val expected = when {
                    (b and 0xE0) == 0xC0 -> 2
                    (b and 0xF0) == 0xE0 -> 3
                    (b and 0xF8) == 0xF0 -> 4
                    else -> return n
                }
                val avail = n - i
                return if (avail < expected) i else n
            }
        }
        return n
    }
}
