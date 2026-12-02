package app.airhand.android.ui.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** 手势：触控板 / 触屏 / 直通三种方式下，手指动作变成什么鼠标操作 */
class GesturesTest {
    private val log = ArrayList<String>()
    private val timers = FakeTimers()
    private lateinit var g: Gestures

    /** 视图 1000×500，画面占满（没有黑边） */
    private val out = object : Gestures.Out {
        override fun toRemote(x: Float, y: Float) = (x / 1000f) to (y / 500f)
        override fun contentSize() = 1000f to 500f
        override fun move(nx: Float, ny: Float) {
            log += "move %.2f %.2f".format(nx, ny)
        }

        override fun delta(nx: Float, ny: Float) {
            log += "delta %.3f %.3f".format(nx, ny)
        }

        override fun button(button: String, down: Boolean) {
            log += "$button ${if (down) "down" else "up"}"
        }

        override fun wheel(dx: Int, dy: Int) {
            log += "wheel $dx $dy"
        }

        override fun zoom(factor: Float, fx: Float, fy: Float) {
            log += "zoom"
        }

        override fun pan(dx: Float, dy: Float) {}
        override fun follow() {}
        override fun haptic() {}
        override fun ripple(x: Float, y: Float) {}
        override fun toggleKeyboard() {
            log += "keyboard"
        }

        override fun touch(id: Int, phase: String, nx: Float, ny: Float) {
            log += "touch %d %s %.2f %.2f".format(id, phase, nx, ny)
        }

        override fun key(code: String, down: Boolean) {
            log += "key $code ${if (down) "down" else "up"}"
        }

        override fun chord(codes: List<String>) {
            log += "chord ${codes.joinToString("+")}"
        }
    }

    class FakeTimers : Gestures.Timers {
        var now = 0L
        private val pending = ArrayList<Pair<Long, () -> Unit>>()
        override fun after(ms: Long, r: () -> Unit): Any {
            val p = (now + ms) to r
            pending += p
            return p
        }

        override fun cancel(token: Any?) {
            pending.remove(token)
        }

        fun advance(ms: Long) {
            val target = now + ms
            while (true) {
                val next = pending.filter { it.first <= target }.minByOrNull { it.first } ?: break
                pending.remove(next)
                now = next.first
                next.second()
            }
            now = target
        }
    }

    private fun p(x: Float, y: Float, id: Int = 0) = Gestures.P(id, x, y)
    private fun buttons() = log.filter { it.startsWith("left") || it.startsWith("right") }

    @Before
    fun setUp() {
        g = Gestures(out, timers, slop = 10f)
    }

    @Test
    fun trackpadTapClicksAtThePointer() {
        g.mode = Gestures.Mode.TRACKPAD
        g.setCursor(0.25f, 0.5f)
        g.down(p(800f, 400f), 0)
        g.up(p(800f, 400f), 80)
        assertEquals(listOf("move 0.25 0.50", "left down", "left up"), log)
    }

    @Test
    fun trackpadSlideMovesThePointerRelatively() {
        g.mode = Gestures.Mode.TRACKPAD
        g.down(p(100f, 100f), 0)
        g.move(listOf(p(150f, 100f)), 100)
        g.move(listOf(p(200f, 100f)), 200)
        g.up(p(200f, 100f), 250)
        assertTrue(g.cursorX > 0.55f)
        assertEquals(0.5f, g.cursorY, 0.001f)
        assertTrue("no clicks: $log", buttons().isEmpty())
    }

    @Test
    fun hiddenRemoteCursorMakesTheTrackpadRelative() {
        g.mode = Gestures.Mode.TRACKPAD
        g.setCursor(0.25f, 0.5f)
        g.relative = true
        // 点一下：不先把光标挪到本机指针的位置（游戏里视角会跳）
        g.down(p(800f, 400f), 0)
        g.up(p(800f, 400f), 80)
        assertEquals(listOf("left down", "left up"), log)
        log.clear()
        // 滑动：发移动量（画面的几分之几），本机画的指针不动
        g.down(p(100f, 100f), 1000)
        g.move(listOf(p(150f, 100f)), 1100)
        g.move(listOf(p(200f, 120f)), 1200)
        g.up(p(200f, 120f), 1250)
        assertTrue("$log", log.isNotEmpty() && log.all { it.startsWith("delta ") })
        assertTrue("$log", log.any { it.startsWith("delta 0.") && !it.startsWith("delta 0.000") })
        assertEquals(0.25f, g.cursorX, 0.001f)
        assertEquals(0.5f, g.cursorY, 0.001f)
    }

    @Test
    fun touchDragBecomesRelativeWhenTheGameHidesTheCursor() {
        g.mode = Gestures.Mode.TOUCH
        g.down(p(500f, 250f), 0)
        assertFalse(g.pressing)
        g.move(listOf(p(540f, 250f)), 50)
        // 拖动开始时还是绝对坐标：移到按下的位置、按下左键
        assertEquals(listOf("move 0.50 0.50", "move 0.50 0.50", "left down", "move 0.54 0.50"), log)
        // 按着左键（RemoteView 据此在松开之前不因为光标出现就改回发位置）
        assertTrue(g.pressing)
        log.clear()
        // 游戏开始转视角，光标隐藏了：之后发手指移动了多少
        g.relative = true
        g.move(listOf(p(640f, 300f)), 100)
        g.up(p(640f, 300f), 150)
        assertEquals(listOf("delta 0.100 0.100", "left up"), log)
        assertFalse(g.pressing)
    }

    @Test
    fun trackpadLongPressIsARightClick() {
        g.mode = Gestures.Mode.TRACKPAD
        g.down(p(100f, 100f), 0)
        timers.advance(Gestures.LONG_PRESS_MS + 10)
        g.up(p(100f, 100f), 600)
        assertEquals(listOf("right down", "right up"), buttons())
    }

    @Test
    fun trackpadTapThenHoldDrags() {
        g.mode = Gestures.Mode.TRACKPAD
        g.down(p(100f, 100f), 0)
        g.up(p(100f, 100f), 60)
        g.down(p(102f, 101f), 150)
        g.move(listOf(p(160f, 101f)), 200)
        g.move(listOf(p(220f, 101f)), 250)
        g.up(p(220f, 101f), 300)
        assertEquals(listOf("left down", "left up", "left down", "left up"), buttons())
        // 拖动期间指针在动
        val i = log.indexOfLast { it == "left down" }
        assertTrue(log.subList(i, log.size).any { it.startsWith("move") })
    }

    @Test
    fun twoFingerTapIsARightClick() {
        g.mode = Gestures.Mode.TRACKPAD
        g.down(p(100f, 100f), 0)
        g.pointerDown(p(200f, 100f, 1), listOf(p(100f, 100f), p(200f, 100f, 1)), 20)
        g.pointerUp(p(0f, 0f, 1), 1, 120)
        g.up(p(100f, 100f), 130)
        assertEquals(listOf("right down", "right up"), buttons())
    }

    @Test
    fun twoFingerDragScrollsNaturally() {
        g.mode = Gestures.Mode.TRACKPAD
        g.down(p(100f, 100f), 0)
        g.pointerDown(p(200f, 100f, 1), listOf(p(100f, 100f), p(200f, 100f, 1)), 10)
        // 手指往下 = 内容往下 = 往上滚（滚轮为正）
        g.move(listOf(p(100f, 130f), p(200f, 130f, 1)), 40)
        g.move(listOf(p(100f, 160f), p(200f, 160f, 1)), 70)
        g.pointerUp(p(0f, 0f, 1), 1, 80)
        g.up(p(100f, 160f), 90)
        val wheel = log.filter { it.startsWith("wheel") }.map { it.split(" ")[2].toInt() }
        assertTrue("wheel: $log", wheel.isNotEmpty() && wheel.all { it > 0 })
        assertTrue(buttons().isEmpty())
    }

    /** 双指滑动按屏幕密度 dp 归一化，且受 touchScrollPercent 和惯性开关控制 */
    @Test
    fun twoFingerScrollRespectsDensitySpeedAndFlingToggle() {
        val highDpi = Gestures(out, timers, slop = 10f, density = 3f)
        highDpi.mode = Gestures.Mode.TRACKPAD
        highDpi.touchScrollPercent = 50
        highDpi.touchScrollFling = false
        highDpi.down(p(100f, 100f), 0)
        highDpi.pointerDown(p(200f, 100f, 1), listOf(p(100f, 100f), p(200f, 100f, 1)), 10)
        highDpi.move(listOf(p(100f, 160f), p(200f, 160f, 1)), 30)
        highDpi.pointerUp(p(0f, 0f, 1), 1, 40)
        highDpi.up(p(100f, 160f), 50)
        val beforeFling = log.filter { it.startsWith("wheel") }.sumOf { it.split(" ")[2].toInt() }
        // 60px / density(3) * 1.5 * 50% = 15
        assertEquals(15, beforeFling)
        timers.advance(500L)
        val afterFling = log.filter { it.startsWith("wheel") }.sumOf { it.split(" ")[2].toInt() }
        assertEquals("fling disabled should stop immediately", beforeFling, afterFling)
    }

    /** 双指滚动速度的上限正好到按 dp 换算之前的速度（每像素 3），再大也不超过 */
    @Test
    fun twoFingerScrollTopsOutAtTheOldSpeed() {
        assertEquals(600, Gestures.maxScrollPercent(3f, 5))
        assertEquals(525, Gestures.maxScrollPercent(2.625f, 5))
        assertEquals(550, Gestures.maxScrollPercent(2.75f, 5))
        // 密度不到 1 的按 1 算
        assertEquals(200, Gestures.maxScrollPercent(0.75f, 5))
        for (percent in listOf(600, 1000)) {
            log.clear()
            val g = Gestures(out, timers, slop = 10f, density = 3f)
            g.mode = Gestures.Mode.TRACKPAD
            g.touchScrollPercent = percent
            g.down(p(100f, 100f), 0)
            g.pointerDown(p(200f, 100f, 1), listOf(p(100f, 100f), p(200f, 100f, 1)), 10)
            g.move(listOf(p(100f, 160f), p(200f, 160f, 1)), 30)
            g.pointerUp(p(0f, 0f, 1), 1, 40)
            g.up(p(100f, 160f), 50)
            // 60 px × 3
            assertEquals("$percent%", 180, log.filter { it.startsWith("wheel") }.sumOf { it.split(" ")[2].toInt() })
        }
    }

    @Test
    fun pinchZoomsTheView() {
        g.mode = Gestures.Mode.TOUCH
        g.down(p(400f, 200f), 0)
        g.pointerDown(p(500f, 200f, 1), listOf(p(400f, 200f), p(500f, 200f, 1)), 10)
        g.move(listOf(p(350f, 200f), p(550f, 200f, 1)), 40)
        g.pointerUp(p(0f, 0f, 1), 1, 60)
        g.up(p(350f, 200f), 70)
        assertTrue(log.contains("zoom"))
        assertTrue(buttons().isEmpty())
    }

    @Test
    fun touchTapClicksWhereTheFingerIs() {
        g.mode = Gestures.Mode.TOUCH
        g.down(p(500f, 250f), 0)
        g.up(p(500f, 250f), 60)
        assertEquals(listOf("move 0.50 0.50", "move 0.50 0.50", "left down", "left up"), log)
    }

    @Test
    fun touchLongPressIsARightClickThere() {
        g.mode = Gestures.Mode.TOUCH
        g.down(p(250f, 125f), 0)
        timers.advance(Gestures.LONG_PRESS_MS + 10)
        g.up(p(250f, 125f), 600)
        assertEquals(listOf("right down", "right up"), buttons())
        assertEquals(0.25f, g.cursorX, 0.001f)
    }

    @Test
    fun touchDragHoldsTheLeftButtonFromTheStart() {
        g.mode = Gestures.Mode.TOUCH
        g.down(p(100f, 100f), 0)
        g.move(listOf(p(300f, 100f)), 50)
        g.up(p(400f, 100f), 100)
        val down = log.indexOf("left down")
        assertEquals("move 0.10 0.20", log[down - 1])
        assertEquals("left up", log.last())
        assertEquals(0.4f, g.cursorX, 0.001f)
    }

    @Test
    fun passthroughQuickTap() {
        g.mode = Gestures.Mode.PASSTHROUGH
        g.down(p(100f, 100f), 0)
        g.up(p(100f, 100f), 30)
        assertEquals(listOf("left down", "left up"), buttons())
    }

    @Test
    fun passthroughHoldIsALongPressOnTheOtherSide() {
        g.mode = Gestures.Mode.PASSTHROUGH
        g.down(p(100f, 100f), 0)
        timers.advance(Gestures.PASSTHROUGH_DELAY_MS + 5)
        assertEquals(listOf("left down"), buttons())
        timers.advance(800)
        g.up(p(100f, 100f), 900)
        assertEquals(listOf("left down", "left up"), buttons())
    }

    @Test
    fun passthroughPinchDoesNotTouchTheOtherPhone() {
        g.mode = Gestures.Mode.PASSTHROUGH
        g.down(p(400f, 200f), 0)
        g.pointerDown(p(500f, 200f, 1), listOf(p(400f, 200f), p(500f, 200f, 1)), 20)
        timers.advance(200)
        g.move(listOf(p(380f, 200f), p(520f, 200f, 1)), 60)
        g.pointerUp(p(0f, 0f, 1), 1, 100)
        g.up(p(380f, 200f), 110)
        assertTrue(buttons().isEmpty())
        assertTrue(log.contains("zoom"))
    }

    @Test
    fun passthroughSwipeStartsRightAway() {
        g.mode = Gestures.Mode.PASSTHROUGH
        g.down(p(500f, 400f), 0)
        g.move(listOf(p(500f, 300f)), 16)
        g.up(p(500f, 100f), 40)
        assertEquals(listOf("left down", "left up"), buttons())
        val down = log.indexOf("left down")
        assertEquals("move 0.50 0.80", log[down - 1])
    }

    @Test
    fun threeFingerTapTogglesTheKeyboard() {
        g.mode = Gestures.Mode.TRACKPAD
        g.down(p(100f, 100f), 0)
        g.pointerDown(p(200f, 100f, 1), listOf(p(100f, 100f), p(200f, 100f, 1)), 10)
        g.pointerDown(p(300f, 100f, 2), listOf(p(100f, 100f), p(200f, 100f, 1), p(300f, 100f, 2)), 20)
        g.pointerUp(p(0f, 0f, 2), 2, 100)
        g.pointerUp(p(0f, 0f, 1), 1, 110)
        g.up(p(100f, 100f), 120)
        assertEquals(listOf("keyboard"), log.filter { it == "keyboard" })
        assertTrue(buttons().isEmpty())
    }

    @Test
    fun multitouchPassesEveryFingerThrough() {
        g.mode = Gestures.Mode.MULTITOUCH
        g.down(p(400f, 250f, id = 5), 0)
        g.pointerDown(p(600f, 250f, id = 9), listOf(p(400f, 250f, 5), p(600f, 250f, 9)), 10)
        g.move(listOf(p(300f, 250f, 5), p(700f, 250f, 9)), 30)
        // 没动的手指不重复发
        g.move(listOf(p(300f, 250f, 5), p(750f, 250f, 9)), 40)
        g.pointerUp(p(750f, 250f, 9), 1, 60)
        g.up(p(300f, 250f, 5), 70)
        assertEquals(
            listOf(
                "touch 0 down 0.40 0.50",
                "touch 1 down 0.60 0.50",
                "touch 0 move 0.30 0.50",
                "touch 1 move 0.70 0.50",
                "touch 1 move 0.75 0.50",
                "touch 1 up 0.75 0.50",
                "touch 0 up 0.30 0.50",
            ),
            log,
        )
    }

    @Test
    fun multitouchReusesFreeSlotsAndCancels() {
        g.mode = Gestures.Mode.MULTITOUCH
        g.down(p(100f, 100f, id = 0), 0)
        g.pointerDown(p(200f, 100f, id = 1), listOf(p(100f, 100f, 0), p(200f, 100f, 1)), 10)
        g.pointerUp(p(100f, 100f, 0), 1, 20)
        // 新手指用空出来的 0 号
        g.pointerDown(p(300f, 100f, id = 2), listOf(p(200f, 100f, 1), p(300f, 100f, 2)), 30)
        // 三指手势也传给对方，不开键盘
        g.pointerDown(p(400f, 100f, id = 3), listOf(p(200f, 100f, 1), p(300f, 100f, 2), p(400f, 100f, 3)), 35)
        g.cancel()
        val events = log.map { it.split(" ").take(3).joinToString(" ") }
        assertEquals(listOf("touch 0 down", "touch 1 down", "touch 0 up", "touch 0 down", "touch 2 down"), events.take(5))
        // 打断时还按着的三个点都松开（顺序不重要）
        assertEquals(setOf("touch 0 cancel", "touch 1 cancel", "touch 2 cancel"), events.drop(5).toSet())
        assertEquals(8, events.size)
        assertTrue(log.none { it == "keyboard" })
        assertTrue(buttons().isEmpty())
    }

    // ───────────── 开着游戏按键：空白处拖动转视角 ─────────────

    @Test
    fun gameKeysTouchDragTurnsTheViewWithoutTheLeftButton() {
        g.mode = Gestures.Mode.TOUCH
        g.relative = true
        g.lookGain = 2f
        g.down(p(500f, 250f), 0)
        g.move(listOf(p(540f, 250f)), 50)
        g.move(listOf(p(590f, 275f)), 100)
        g.up(p(590f, 275f), 150)
        // 不按左键（拖一下视角不该开枪），移动量乘上灵敏度；松手也不算点击
        assertEquals(listOf("delta 0.080 0.000", "delta 0.100 0.100"), log)
        assertFalse(g.pressing)
    }

    @Test
    fun gameKeysTapStillClicks() {
        g.mode = Gestures.Mode.TOUCH
        g.relative = true
        g.lookGain = 1f
        g.down(p(500f, 250f), 0)
        g.up(p(500f, 250f), 80)
        assertEquals(listOf("left down", "left up"), log)
    }

    @Test
    fun gameKeysRestingThumbNeitherRightClicksNorClicks() {
        // 转视角时拇指常常搭在屏幕上不动：不能因此开镜（右键）或者松手时开枪（左键）
        for (m in listOf(Gestures.Mode.TOUCH, Gestures.Mode.TRACKPAD)) {
            log.clear()
            g.mode = m
            g.relative = true
            g.lookGain = 1f
            val t0 = timers.now
            g.down(p(500f, 250f), t0)
            timers.advance(Gestures.LONG_PRESS_MS + 500)
            g.up(p(500f, 250f), timers.now)
            assertTrue("$m: $log", buttons().isEmpty())
        }
    }

    @Test
    fun gameKeysTrackpadLookHasNoAcceleration() {
        g.mode = Gestures.Mode.TRACKPAD
        g.relative = true
        g.lookGain = 1f
        g.down(p(100f, 100f), 0)
        g.move(listOf(p(120f, 100f)), 10)
        // 很快地划：平时会加速，转视角时不加速
        g.move(listOf(p(320f, 100f)), 20)
        g.up(p(320f, 100f), 30)
        assertEquals(listOf("delta 0.020 0.000", "delta 0.200 0.000"), log)
    }

    @Test
    fun gameKeysLeaveTheVisibleCursorAlone() {
        // 被控端显示着光标（游戏菜单）：和平时一样，拖动 = 按着左键拖
        g.mode = Gestures.Mode.TOUCH
        g.lookGain = 1f
        g.down(p(500f, 250f), 0)
        g.move(listOf(p(540f, 250f)), 50)
        g.up(p(540f, 250f), 100)
        assertEquals(listOf("left down", "left up"), buttons())
    }

    @Test
    fun accelerationIsBounded() {
        assertEquals(0.7f, Gestures.accel(0f), 0.001f)
        assertEquals(2.4f, Gestures.accel(100f), 0.001f)
        assertTrue(Gestures.accel(1f) > 1f)
    }

    // ───────────── M2：类 macOS 触控板引擎 ─────────────

    @Test
    fun macAccelFollowsThreeSegmentSCurve() {
        assertEquals(0.42f, Gestures.macAccel(0f), 0.001f)
        assertEquals(0.72f, Gestures.macAccel(18f), 0.001f)
        assertTrue(Gestures.macAccel(60f) in 1.1f..1.6f)
        assertEquals(2.20f, Gestures.macAccel(110f), 0.01f)
        assertTrue(Gestures.macAccel(250f) > 2.5f)
        assertEquals(3.6f, Gestures.macAccel(50_000f), 0.001f)
    }

    @Test
    fun threeFingerDragWith300msRelayAndInstantTapRelease() {
        g.mode = Gestures.Mode.TRACKPAD
        g.threeFingerDrag = true
        // 三指落下并拖动 -> 按下左键并移动指针
        g.down(p(100f, 100f, 0), 0)
        g.pointerDown(p(140f, 100f, 1), listOf(p(100f, 100f, 0), p(140f, 100f, 1)), 5)
        g.pointerDown(p(180f, 100f, 2), listOf(p(100f, 100f, 0), p(140f, 100f, 1), p(180f, 100f, 2)), 10)
        g.move(listOf(p(140f, 100f, 0), p(180f, 100f, 1), p(220f, 100f, 2)), 40)
        assertEquals(listOf("left down"), buttons())
        assertTrue(g.pressing)

        // 三指抬起进入 300ms 接力窗口：左键尚未松开
        g.pointerUp(p(220f, 100f, 2), 2, 60)
        g.pointerUp(p(180f, 100f, 1), 1, 65)
        g.up(p(140f, 100f, 0), 70)
        assertEquals(listOf("left down"), buttons())
        assertTrue(g.pressing)

        // 150ms 后三指再次落下接力拖动：不产生额外点击，继续按着左键拖
        timers.advance(150)
        g.down(p(100f, 100f, 0), 220)
        g.pointerDown(p(140f, 100f, 1), listOf(p(100f, 100f, 0), p(140f, 100f, 1)), 225)
        g.pointerDown(p(180f, 100f, 2), listOf(p(100f, 100f, 0), p(140f, 100f, 1), p(180f, 100f, 2)), 230)
        g.move(listOf(p(150f, 100f, 0), p(190f, 100f, 1), p(230f, 100f, 2)), 260)
        assertEquals(listOf("left down"), buttons())

        // 抬起后单指轻点立即释放左键（吞掉额外点击）
        g.pointerUp(p(230f, 100f, 2), 2, 280)
        g.pointerUp(p(190f, 100f, 1), 1, 285)
        g.up(p(150f, 100f, 0), 290)
        g.down(p(200f, 200f, 0), 330)
        g.up(p(200f, 200f, 0), 360)
        assertEquals(listOf("left down", "left up"), buttons())
        assertFalse(g.pressing)
    }

    @Test
    fun threeFingerDragReleasesAfter300msTimeout() {
        g.mode = Gestures.Mode.TRACKPAD
        g.threeFingerDrag = true
        g.down(p(100f, 100f, 0), 0)
        g.pointerDown(p(140f, 100f, 1), listOf(p(100f, 100f, 0), p(140f, 100f, 1)), 5)
        g.pointerDown(p(180f, 100f, 2), listOf(p(100f, 100f, 0), p(140f, 100f, 1), p(180f, 100f, 2)), 10)
        g.move(listOf(p(140f, 100f, 0), p(180f, 100f, 1), p(220f, 100f, 2)), 40)
        g.pointerUp(p(220f, 100f, 2), 2, 60)
        g.pointerUp(p(180f, 100f, 1), 1, 65)
        g.up(p(140f, 100f, 0), 70)
        assertEquals(listOf("left down"), buttons())
        timers.advance(Gestures.DRAG_RELAY_MS + 10)
        assertEquals(listOf("left down", "left up"), buttons())
        assertFalse(g.pressing)
    }

    @Test
    fun fourFingerSwipeAndThreeFingerSwipeSendWorkspaceChords() {
        g.mode = Gestures.Mode.TRACKPAD
        // 四指上滑 -> Win + Tab
        val f0 = listOf(p(100f, 200f, 0), p(140f, 200f, 1), p(180f, 200f, 2), p(220f, 200f, 3))
        g.down(f0[0], 0)
        g.pointerDown(f0[1], f0.take(2), 5)
        g.pointerDown(f0[2], f0.take(3), 10)
        g.pointerDown(f0[3], f0, 15)
        g.move(f0.map { it.copy(y = it.y - 60f) }, 50)
        assertEquals(listOf("chord MetaLeft+Tab"), log.filter { it.startsWith("chord") })

        // 关闭三指拖移 -> 三指右滑切换左侧虚拟桌面
        log.clear()
        g.cancel()
        g.threeFingerDrag = false
        val t0 = listOf(p(100f, 200f, 0), p(140f, 200f, 1), p(180f, 200f, 2))
        g.down(t0[0], 100)
        g.pointerDown(t0[1], t0.take(2), 105)
        g.pointerDown(t0[2], t0, 110)
        g.move(t0.map { it.copy(x = it.x + 60f) }, 140)
        assertEquals(listOf("chord ControlLeft+MetaLeft+ArrowLeft"), log.filter { it.startsWith("chord") })
    }

    @Test
    fun twoFingerScrollAxisLockExponentialInertiaAndTouchToStop() {
        g.mode = Gestures.Mode.TRACKPAD
        g.touchScrollFling = true
        g.down(p(100f, 100f, 0), 0)
        g.pointerDown(p(200f, 100f, 1), listOf(p(100f, 100f, 0), p(200f, 100f, 1)), 10)
        // 小角度（<15°）斜向纵滑：横轴应被 15° 主轴锁过滤为 0
        g.move(listOf(p(104f, 150f, 0), p(204f, 150f, 1)), 25)
        g.move(listOf(p(108f, 210f, 0), p(208f, 210f, 1)), 40)
        val wheelsDuringDrag = log.filter { it.startsWith("wheel") }.map { it.split(" ")[1].toInt() to it.split(" ")[2].toInt() }
        assertTrue(wheelsDuringDrag.isNotEmpty())
        assertTrue("horizontal drift locked to 0: $wheelsDuringDrag", wheelsDuringDrag.all { it.first == 0 && it.second > 0 })

        // 松手触发指数衰减惯性
        g.pointerUp(p(208f, 210f, 1), 1, 45)
        g.up(p(108f, 210f, 0), 50)
        val countBeforeFling = log.count { it.startsWith("wheel") }
        timers.advance(80)
        val countMidFling = log.count { it.startsWith("wheel") }
        assertTrue("exponential fling emitted frames", countMidFling > countBeforeFling)

        // 惯性滚动期间单指轻触：立即刹停且吞掉误点（不触发左键点击）
        g.down(p(300f, 300f, 0), 130)
        g.up(p(300f, 300f, 0), 160)
        assertTrue("touch-to-stop must not click: $log", buttons().isEmpty())
        val countAfterStop = log.count { it.startsWith("wheel") }
        timers.advance(200)
        assertEquals("fling stays stopped after touch", countAfterStop, log.count { it.startsWith("wheel") })
    }

    @Test
    fun pinchRemoteZoomSendsCtrlWheelAndReleasesCtrl() {
        g.mode = Gestures.Mode.TRACKPAD
        g.pinchRemoteZoom = true
        g.down(p(400f, 200f, 0), 0)
        g.pointerDown(p(500f, 200f, 1), listOf(p(400f, 200f, 0), p(500f, 200f, 1)), 10)
        g.move(listOf(p(350f, 200f, 0), p(550f, 200f, 1)), 40)
        g.pointerUp(p(550f, 200f, 1), 1, 60)
        g.up(p(350f, 200f, 0), 70)
        assertTrue(log.contains("key ControlLeft down"))
        assertTrue(log.any { it.startsWith("wheel 0 ") })
        assertTrue(log.contains("key ControlLeft up"))
        assertFalse(log.contains("zoom"))
    }

    @Test
    fun palmRejectionAndPostTypingSuppression() {
        g.mode = Gestures.Mode.TRACKPAD
        g.palmMajorPx = 80f
        // 手掌误触（major >= palmMajorPx）被忽略
        g.down(Gestures.P(0, 500f, 300f, major = 95f), 0)
        g.up(Gestures.P(0, 500f, 300f, major = 95f), 40)
        assertTrue(buttons().isEmpty())

        // 外接键盘打字后 250ms 内单指轻点被抑制
        g.notifyKeyTyped(1000L)
        g.down(p(500f, 300f), 1100L)
        g.up(p(500f, 300f), 1150L)
        assertTrue(buttons().isEmpty())

        // 超过 250ms 后恢复正常轻点
        g.down(p(500f, 300f), 1300L)
        g.up(p(500f, 300f), 1350L)
        assertEquals(listOf("left down", "left up"), buttons())
    }
}
