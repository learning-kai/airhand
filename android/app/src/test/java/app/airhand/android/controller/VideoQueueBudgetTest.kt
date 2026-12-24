package app.airhand.android.controller

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class VideoQueueBudgetTest {
    @Test
    fun catchUpDoesNotStarvePresentationAtHighRefreshRates() {
        assertTrue(DecoderQueueBudget.skipForCatchUp(3, 20_000_000, 5_000_000, 120))
        assertFalse(DecoderQueueBudget.skipForCatchUp(3, 20_000_000, 13_000_000, 120))
        assertFalse(DecoderQueueBudget.skipForCatchUp(2, 50_000_000, 17_000_000, 90))
        assertFalse(DecoderQueueBudget.skipForCatchUp(0, 80_000_000, 1_000_000, 120))
        assertFalse(DecoderQueueBudget.skipForCatchUp(1, 10_000_000, 1_000_000, 60))
    }

    @Test
    fun capsPendingAndDecodingFramesAsOneQueue() {
        // 30fps -> 6 帧, 60fps -> 8 帧, 120fps -> 12 帧
        assertFalse(DecoderQueueBudget.isFull(pending = 2, decoding = 3, syncEnabled = false, targetFps = 30))
        assertTrue(DecoderQueueBudget.isFull(pending = 3, decoding = 3, syncEnabled = false, targetFps = 30))
        // 60fps 下天玑 AV1 硬件流水线常驻 3 帧 + 2 帧轻微网络突发不应误触发 flush
        assertFalse(DecoderQueueBudget.isFull(pending = 2, decoding = 3, syncEnabled = false, targetFps = 60))
        assertFalse(DecoderQueueBudget.isFull(pending = 3, decoding = 4, syncEnabled = false, targetFps = 60))
        assertTrue(DecoderQueueBudget.isFull(pending = 4, decoding = 4, syncEnabled = false, targetFps = 60))
        assertFalse(DecoderQueueBudget.isFull(pending = 7, decoding = 4, syncEnabled = false, targetFps = 120))
        assertTrue(DecoderQueueBudget.isFull(pending = 8, decoding = 4, syncEnabled = false, targetFps = 120))
    }

    @Test
    fun permitsAudioSyncToHoldFramesUntilTheirPlaybackTime() {
        assertFalse(DecoderQueueBudget.isFull(pending = 119, decoding = 12, syncEnabled = true, targetFps = 60))
        assertTrue(DecoderQueueBudget.isFull(pending = 120, decoding = 12, syncEnabled = true, targetFps = 60))
    }

    @Test
    fun expiresRealtimeBacklogBasedOnFrameRate() {
        val ms = 1_000_000L
        // 60fps / 120fps -> 下限 90ms
        assertFalse(DecoderQueueBudget.isExpired(89 * ms, 120))
        assertTrue(DecoderQueueBudget.isExpired(90 * ms, 120))
        assertFalse(DecoderQueueBudget.isExpired(89 * ms, 60))
        assertTrue(DecoderQueueBudget.isExpired(90 * ms, 60))
        // 30fps -> 116.6ms (3500ms / 30)
        assertFalse(DecoderQueueBudget.isExpired(116 * ms, 30))
        assertTrue(DecoderQueueBudget.isExpired(117 * ms, 30))
        // 未知帧率 -> 180ms 上限
        assertFalse(DecoderQueueBudget.isExpired(179 * ms, 0))
        assertTrue(DecoderQueueBudget.isExpired(180 * ms, 0))
    }

    @Test
    fun hardBacklogThresholdsAllowSoftCatchupBeforeFlush() {
        val ms = 1_000_000L
        // 软阈值 (8帧/90ms) 先于硬阈值 (21帧/320ms) 触发，允许快解跳过渲染无损追赶
        assertFalse(DecoderQueueBudget.isHardFull(pending = 12, decoding = 6, syncEnabled = false, targetFps = 60))
        assertTrue(DecoderQueueBudget.isHardFull(pending = 15, decoding = 6, syncEnabled = false, targetFps = 60))
        assertFalse(DecoderQueueBudget.isHardFull(pending = 28, decoding = 7, syncEnabled = false, targetFps = 120))
        assertTrue(DecoderQueueBudget.isHardFull(pending = 30, decoding = 6, syncEnabled = false, targetFps = 120))
        assertFalse(DecoderQueueBudget.isHardExpired(319 * ms, 60))
        assertTrue(DecoderQueueBudget.isHardExpired(320 * ms, 60))
        assertFalse(DecoderQueueBudget.isHardExpired(499 * ms, 0))
        assertTrue(DecoderQueueBudget.isHardExpired(500 * ms, 0))
    }
}
