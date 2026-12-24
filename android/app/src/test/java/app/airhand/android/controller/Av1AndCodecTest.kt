package app.airhand.android.controller

import app.airhand.android.core.Codec
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class Av1AndCodecTest {
    @Test
    fun initialCodecFollowsPriorityNotEnumOrder() {
        // VideoDecoder.decodable 按 Codec.entries 顺序排列（H264, H265, AV1）：
        // 自动模式必须按 Codec.PRIORITY（AV1 > H265 > H264）选择，避免连接初先用 H.264 再在 Hello 中途切 AV1
        val allDecodable = listOf(Codec.H264, Codec.H265, Codec.AV1)
        assertEquals(Codec.AV1, RemoteSession.initialCodec("", allDecodable))
        assertEquals(Codec.H265, RemoteSession.initialCodec("", listOf(Codec.H264, Codec.H265)))
        assertEquals(Codec.H264, RemoteSession.initialCodec("", listOf(Codec.H264)))
        assertEquals(Codec.H264, RemoteSession.initialCodec("", emptyList()))
    }

    @Test
    fun initialCodecRespectsSavedUserPreferenceWhenDecodable() {
        val allDecodable = listOf(Codec.H264, Codec.H265, Codec.AV1)
        assertEquals(Codec.H265, RemoteSession.initialCodec("h265", allDecodable))
        assertEquals(Codec.H264, RemoteSession.initialCodec("h264", allDecodable))
        // 用户保存的格式若本机不支持，回退到最高优先级格式
        assertEquals(Codec.H265, RemoteSession.initialCodec("av1", listOf(Codec.H264, Codec.H265)))
    }

    @Test
    fun av1ObuDetectsSequenceHeaderAfterTemporalDelimiter() {
        // OBU_TEMPORAL_DELIMITER (type=2, has_size=1 -> 0x12, size=0 -> 0x00)
        // + OBU_SEQUENCE_HEADER (type=1, has_size=1 -> 0x0A, size=4, payload 4 bytes)
        val keyFrame = byteArrayOf(
            0x12, 0x00,
            0x0A, 0x04, 0x00, 0x00, 0x00, 0x00,
            0x32, 0x02, 0x10, 0x20,
        )
        assertTrue(Av1Obu.hasSequenceHeader(keyFrame, 0, keyFrame.size))

        // 带前导包头 offset 时也能正确识别
        val withHeader = byteArrayOf(0x01, 0x02, 0x03) + keyFrame
        assertTrue(Av1Obu.hasSequenceHeader(withHeader, 3, keyFrame.size))
    }

    @Test
    fun av1ObuRejectsDeltaWithoutSequenceHeaderAndTruncatedData() {
        // 只有 OBU_TEMPORAL_DELIMITER + OBU_FRAME (type=6, has_size=1 -> 0x32)
        val deltaFrame = byteArrayOf(
            0x12, 0x00,
            0x32, 0x04, 0x11, 0x22, 0x33, 0x44,
        )
        assertFalse(Av1Obu.hasSequenceHeader(deltaFrame, 0, deltaFrame.size))
        // 禁止位为 1 的非法字节
        assertFalse(Av1Obu.hasSequenceHeader(byteArrayOf(0x8A.toByte(), 0x00), 0, 2))
        // 空或截断数据安全返回 false
        assertFalse(Av1Obu.hasSequenceHeader(ByteArray(0), 0, 0))
        assertFalse(Av1Obu.hasSequenceHeader(byteArrayOf(0x12, 0x7F), 0, 2))
    }

    @Test
    fun decoderStallRecoveryRequiresLivePacketsAndAStaleRenderedStream() {
        val now = 10_000_000_000L

        assertFalse(
            DecoderStallGuard.shouldRecover(
                hasReadyFrame = false,
                nowNs = now + 2_000_000_000L,
                lastPacketNs = now,
                lastOutputNs = now,
                lastRecoveryNs = 0,
            ),
        )
        assertFalse(
            DecoderStallGuard.shouldRecover(
                hasReadyFrame = true,
                nowNs = now + 1_499_999_999L,
                lastPacketNs = now + 1_200_000_000L,
                lastOutputNs = now,
                lastRecoveryNs = 0,
            ),
        )
        assertTrue(
            DecoderStallGuard.shouldRecover(
                hasReadyFrame = true,
                nowNs = now + 1_500_000_000L,
                lastPacketNs = now + 1_200_000_000L,
                lastOutputNs = now,
                lastRecoveryNs = 0,
            ),
        )
        assertFalse(
            DecoderStallGuard.shouldRecover(
                hasReadyFrame = true,
                nowNs = now + 1_700_000_001L,
                lastPacketNs = now + 1_200_000_000L,
                lastOutputNs = now,
                lastRecoveryNs = 0,
            ),
        )
    }

    @Test
    fun decoderStallRecoveryHonorsTheFiveSecondCooldownBoundary() {
        val now = 20_000_000_000L
        val packetAt = now - 200_000_000L
        val outputAt = now - 1_500_000_000L

        assertTrue(
            DecoderStallGuard.shouldRecover(
                hasReadyFrame = true,
                nowNs = now,
                lastPacketNs = packetAt,
                lastOutputNs = outputAt,
                lastRecoveryNs = now - 5_000_000_000L,
            ),
        )
        assertFalse(
            DecoderStallGuard.shouldRecover(
                hasReadyFrame = true,
                nowNs = now,
                lastPacketNs = packetAt,
                lastOutputNs = outputAt,
                lastRecoveryNs = now - 4_999_999_999L,
            ),
        )
    }
}
