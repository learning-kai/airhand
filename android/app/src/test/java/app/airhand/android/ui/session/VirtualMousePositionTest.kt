package app.airhand.android.ui.session

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import org.junit.Assert.assertEquals
import org.junit.Test

class VirtualMousePositionTest {
    @Test
    fun movesThePictureOnlyAtTheEdgesAndLeavesRoomForTheMouse() {
        for (size in listOf(400f, 800f, 1600f)) {
            var origin = (800f - size) / 2
            for (index in (0..100) + (100 downTo 0)) {
                val pointer = index / 100f * size
                origin = mouseViewportOrigin(origin, size, pointer, 800f, 6f, 180f)
                val hotspot = origin + pointer
                check(hotspot in 5.99f..620.01f)
                if (size <= 800f && index == 50) assertEquals(400f, hotspot, 0.01f)
                if (size >= 800f && index == 100) assertEquals(620f, hotspot, 0.01f)
            }
        }
    }

    @Test
    fun wheelSelectsOneAxisAndReturnsToNeutral() {
        assertEquals(IntOffset.Zero, wheelStep(Offset(2f, -4f), 7f))
        assertEquals(IntOffset(120, 0), wheelStep(Offset(20f, -10f), 7f))
        assertEquals(IntOffset(-120, 0), wheelStep(Offset(-21f, 10f), 7f))
        assertEquals(IntOffset(0, 120), wheelStep(Offset(1f, -20f), 7f))
        assertEquals(IntOffset(0, -120), wheelStep(Offset(1f, 20f), 7f))
    }

    @Test
    fun keepsFloatingMouseInsideRemoteView() {
        assertEquals(
            IntOffset(240, 300),
            clampMousePosition(IntOffset(500, 700), IntSize(400, 500), IntSize(160, 200)),
        )
    }

    @Test
    fun keepsCollapsedMouseReachableAfterRotationAndResize() {
        val dock = IntSize(44, 44)
        val corner = clampMousePosition(IntOffset(900, 700), IntSize(844, 390), dock, 6)
        assertEquals(IntOffset(794, 340), corner)
        assertEquals(IntOffset(340, 340), clampMousePosition(corner, IntSize(390, 844), dock, 6))
        assertEquals(IntOffset(6, 6), clampMousePosition(IntOffset(-100, -10), IntSize(320, 568), dock, 6))
        assertEquals(IntOffset(1, 0), clampMousePosition(corner, IntSize(46, 42), dock, 6))
    }

    @Test
    fun clampsToOriginWhenWidgetExceedsRemoteView() {
        assertEquals(
            IntOffset.Zero,
            clampMousePosition(IntOffset(30, 30), IntSize(100, 120), IntSize(160, 200)),
        )
    }

    @Test
    fun gripRetainsFractionalSensitivityAndIncludesRelease() {
        val moves = mutableListOf<Pair<Float, Float>>()
        val grip = MouseGrip(50) { x, y -> moves += x to y }
        grip.down(0f, 0f)
        grip.move(2f, 0f)
        grip.move(8f, 0f)
        grip.move(10f, 0f)
        grip.down(10f, 10f)
        grip.move(42f, 16f)
        assertEquals(listOf(1f to 0f, 3f to 0f, 1f to 0f, 16f to 3f), moves)
    }

    @Test
    fun gripIgnoresTapsAndJitterAndPreservesShortAndReversedDrags() {
        val moves = mutableListOf<Pair<Float, Float>>()
        val grip = MouseGrip(100) { x, y -> moves += x to y }
        grip.down(1f, 1f)
        grip.move(1f, 1f)
        grip.down(10f, 10f)
        grip.move(11f, 10f)
        assertEquals(emptyList<Pair<Float, Float>>(), moves)
        grip.move(12f, 10f)
        grip.down(20f, 20f)
        grip.move(27f, 20f)
        grip.move(20f, 20f)
        assertEquals(listOf(2f to 0f, 7f to 0f, -7f to 0f), moves)
    }
}
