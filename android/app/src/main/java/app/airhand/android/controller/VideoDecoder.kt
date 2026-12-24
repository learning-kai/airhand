package app.airhand.android.controller

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Log
import android.view.Choreographer
import android.view.Surface
import app.airhand.android.core.Codec
import app.airhand.android.core.DecoderStats
import app.airhand.android.core.StageMetric
import java.nio.ByteBuffer
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.roundToInt

/** 一帧画面（`airhand_link` 的视频包去掉头），确认回调至多执行一次；直接缓冲区回收同样幂等至多一次。 */
class VideoPacket(
    val seq: Int,
    val key: Boolean,
    val codec: Codec,
    val width: Int,
    val height: Int,
    val ptsUs: Long,
    val data: ByteArray = ByteArray(0),
    val offset: Int,
    val length: Int,
    ack: () -> Unit,
    val colorHdr: Media.ColorHdr? = null,
    val receivedAtNs: Long = System.nanoTime(),
    val directBuf: ByteBuffer? = null,
    private val recycleCb: (() -> Unit)? = null,
) {
    private val acknowledge = ack
    private var acknowledged = false
    private val recycled = AtomicBoolean(false)
    var decodeDeadlineNs = 0L

    fun ack() {
        if (acknowledged) return
        acknowledged = true
        acknowledge()
    }

    fun recycle() {
        if (recycled.compareAndSet(false, true)) {
            recycleCb?.invoke()
        }
    }

    /** 仅在关键帧解析 CSD / AV1 Sequence Header 时按需抽取字节数组 */
    fun payloadBytes(): Triple<ByteArray, Int, Int> {
        val dbuf = directBuf ?: return Triple(data, offset, length)
        val out = ByteArray(length)
        val dup = dbuf.duplicate()
        dup.limit(offset + length)
        dup.position(offset)
        dup.get(out)
        return Triple(out, 0, length)
    }
}

/**
 * 硬件解码（MediaCodec 异步模式），支持按音频播放时钟定时显示到 Surface。
 *
 * * 低延迟模式送入解码器后确认；音画同步模式在有界等待队列中确认，避免主动等待被误判为网络拥塞；
 * * 格式 / 分辨率 / HDR 模式变了、解码出错、Surface 换了：重建解码器，从下一个关键帧开始（主动向被控端要关键帧）；
 * * 没有 Surface（应用在后台）时收到的帧直接确认、丢掉；
 * * 画面尺寸超出本机解码器的能力（例如竖屏手机的 1080×2400 之于只到 1080p 的电视）：照样试着解码，
 *   同时通过 `onTooLarge` 让会话请对方缩小画面。
 *
 * `onStats`：现在用的解码器和一帧解码要多久（画面上方的状态信息用）。解码器建好、关掉时马上报（关掉时是 null），
 * 之后解出画面时最多 [STATS_EVERY_MS] 报一次；在解码线程上调用。
 */
class VideoDecoder(
    private val sync: AvSync,
    private val requestKeyframe: () -> Unit,
    private val onError: (String) -> Unit = {},
    private val onTooLarge: (Codec, Int, Int) -> Unit = { _, _, _ -> },
    private val onStats: (DecoderStats?) -> Unit = {},
    private val onHdrChanged: (Boolean) -> Unit = {},
    private val onFrameReady: (Boolean) -> Unit = {},
    private val onDecodedFrame: () -> Unit = {},
) {
    private val thread = HandlerThread("airhand-decode", android.os.Process.THREAD_PRIORITY_URGENT_DISPLAY).apply { start() }
    private val handler = Handler(thread.looper)

    private var surface: Surface? = null
    private var codec: MediaCodec? = null
    private var config: Triple<Codec, Int, Int>? = null
    private var activeHdr = false
    private var targetFps = 0
    private var displayMaxHz = 0f
    private var activeCallback: Callback? = null
    private var activeCsdHash = 0
    private var activeLowLatency = false
    private var lowLatencyBroken = false
    private var firstFrameWatchdog: Runnable? = null

    /** 现在用的解码器（[onStats] 报的）和上次报的时刻（elapsedRealtime） */
    private var active: DecoderStats? = null
    private var statsAt = 0L
    private val pending = ArrayDeque<VideoPacket>()
    private val freeInputs = ArrayDeque<Int>()
    private var needKey = true
    private var lastKeyRequest = 0L
    private var awaitingPostFlushFrame = false
    private var lastFlushNs = 0L
    private var released = false
    private var frameReady = false
    private var pendingBytes = 0L
    private var background = false
    private val preSurfaceBuf = ArrayDeque<VideoPacket>()
    private var preSurfaceBytes = 0L
    private var decodeAvgNs = 0L
    private var receiveToDecodeAvgNs = 0L
    private val decodeWindow = PercentileWindow()
    private val recvToDecodeWindow = PercentileWindow()
    private val presentWindow = PercentileWindow()
    private val frameGaps = PercentileWindow()
    private var lastPresentedNs = 0L
    private val pendingPresent = LinkedHashMap<Long, Long>()
    private var renderedCount = 0
    private var renderedWindowStartNs = 0L
    private var renderedFps: Float? = null
    private var dropDecodeCount = 0
    private var dropRenderExpiredCount = 0
    private var lastRenderedOutputNs = 0L
    private var lastPacketNs = 0L
    private var lastStallRecoveryNs = 0L
    private var choreographer: Choreographer? = null
    private data class FrameTiming(val receivedNs: Long, val queuedNs: Long)
    private val decoding = HashMap<Long, FrameTiming>()
    private val feedTask = Runnable { feed() }

    /** 开关改变、声音结束：重新计算等待时间，让画面及时恢复低延迟。 */
    fun refreshTiming() {
        handler.post { feed() }
    }

    /** 标记应用是否处于后台：仅前台启动等 Surface 挂载期间才缓存首段 GOP，后台直接丢弃省内存 */
    fun setBackground(bg: Boolean) {
        handler.post {
            background = bg
            if (bg) clearPreSurfaceBuf()
        }
    }

    private fun clearPreSurfaceBuf() {
        preSurfaceBuf.clear()
        preSurfaceBytes = 0L
    }

    /** 告诉 Surface 目标帧率，同时绝不把 120/144Hz 高刷屏强行降频锁到 60Hz */
    fun setTargetFps(fps: Int) {
        handler.post {
            if (targetFps == fps) return@post
            targetFps = fps
            resetCadence()
            surface?.let { applySurfaceFrameRate(it, fps) }
        }
    }

    /** 记录本机屏幕支持的最高刷新率（如 144Hz），让 Surface 投票维持高刷以缩短 VSync 呈像延迟 */
    fun setDisplayMaxHz(hz: Float) {
        handler.post {
            if (hz <= 0f || displayMaxHz == hz) return@post
            displayMaxHz = hz
            surface?.let { applySurfaceFrameRate(it, targetFps) }
        }
    }

    private fun applySurfaceFrameRate(s: Surface, fps: Int) {
        // 严禁把 60fps 视频流用 CHANGE_FRAME_RATE_ALWAYS 强行把 120/144Hz 屏幕降频到 60Hz：
        // 优先向 SurfaceFlinger 投票本机最高刷新率（或至少 max(fps, 120)），把 VSync 等待从 16.7ms 压到 6.9~8.3ms。
        val voteHz = when {
            displayMaxHz >= 90f -> maxOf(displayMaxHz, fps.toFloat())
            fps > 0 -> maxOf(fps.toFloat(), 120f)
            else -> return
        }
        val strategy = if (displayMaxHz >= 90f) {
            Surface.CHANGE_FRAME_RATE_ALWAYS
        } else {
            Surface.CHANGE_FRAME_RATE_ONLY_IF_SEAMLESS
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            runCatching {
                s.setFrameRate(voteHz, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT, strategy)
            }
        } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            runCatching {
                s.setFrameRate(voteHz, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT)
            }
        }
    }

    fun setSurface(s: Surface?) {
        if (s == null && Thread.currentThread() !== thread) {
            // SurfaceView.surfaceDestroyed 返回后系统立即销毁底层 Surface：必须同步释放解码器，杜绝向已销毁 Surface 渲染崩溃
            val done = java.util.concurrent.CountDownLatch(1)
            val posted = handler.post {
                applySurface(null)
                done.countDown()
            }
            if (posted) {
                runCatching { done.await(500, java.util.concurrent.TimeUnit.MILLISECONDS) }
            }
            return
        }
        handler.post { applySurface(s) }
    }

    private fun applySurface(s: Surface?) {
        if (surface === s) return
        resetFrameReady()
        surface = s
        pending.forEach { it.ack(); it.recycle() }
        pending.clear()
        releaseCodec()
        needKey = true
        if (s != null) {
            applySurfaceFrameRate(s, targetFps)
            val now = System.nanoTime()
            val firstCached = preSurfaceBuf.firstOrNull()
            if (firstCached != null && firstCached.key && now - firstCached.receivedAtNs <= PRE_SURFACE_MAX_AGE_NS) {
                val replay = ArrayList<VideoPacket>(preSurfaceBuf.size)
                while (preSurfaceBuf.isNotEmpty()) replay.add(preSurfaceBuf.removeFirst())
                preSurfaceBytes = 0L
                for (pkt in replay) {
                    onPacket(pkt)
                }
            } else {
                clearPreSurfaceBuf()
                askKeyframe(force = true)
            }
        }
    }

    fun submit(p: VideoPacket) {
        handler.post { onPacket(p) }
    }

    /** 从后台或系统相机/相册切回前台时，若尚未拿到新首帧则立即强制请求关键帧，避免 Surface 恢复后卡黑屏 */
    fun requestResumeKeyframe() {
        handler.post {
            if (!released && surface != null && !frameReady) {
                needKey = true
                askKeyframe(force = true)
            }
        }
    }

    /** 会话断了重连：之前排队的帧属于旧会话，丢掉（不再确认），从关键帧重新开始 */
    fun resetStream() {
        handler.post {
            resetFrameReady()
            clearPreSurfaceBuf()
            pending.forEach { it.recycle() }
            pending.clear()
            releaseCodec()
            needKey = true
        }
    }

    fun release() {
        handler.post {
            released = true
            resetFrameReady()
            clearPreSurfaceBuf()
            pending.forEach { it.ack(); it.recycle() }
            pending.clear()
            releaseCodec()
            thread.quitSafely()
        }
    }

    private fun resetFrameReady() {
        if (!frameReady) return
        frameReady = false
        onFrameReady(false)
    }

    private fun askKeyframe(force: Boolean = false) {
        val now = SystemClock.elapsedRealtime()
        if (force || now - lastKeyRequest > 500) {
            lastKeyRequest = now
            requestKeyframe()
        }
    }

    private fun cachePreSurfacePacket(p: VideoPacket) {
        if (p.length <= 0 || p.length > PRE_SURFACE_MAX_BYTES) return
        if (p.key) {
            clearPreSurfaceBuf()
        } else if (preSurfaceBuf.isEmpty() ||
            preSurfaceBuf.size >= PRE_SURFACE_MAX_FRAMES ||
            preSurfaceBytes + p.length > PRE_SURFACE_MAX_BYTES
        ) {
            return
        }
        val (bytes, off, len) = p.payloadBytes()
        val copy = if (off == 0 && len == bytes.size) bytes else bytes.copyOfRange(off, off + len)
        preSurfaceBuf.addLast(
            VideoPacket(
                seq = p.seq,
                key = p.key,
                codec = p.codec,
                width = p.width,
                height = p.height,
                ptsUs = p.ptsUs,
                data = copy,
                offset = 0,
                length = copy.size,
                ack = {},
                colorHdr = p.colorHdr,
                receivedAtNs = p.receivedAtNs,
            ),
        )
        preSurfaceBytes += copy.size
    }

    private fun onPacket(p: VideoPacket) {
        if (released) {
            p.ack()
            p.recycle()
            return
        }
        if (surface == null) {
            if (!background && !frameReady) {
                cachePreSurfacePacket(p)
            }
            p.ack()
            p.recycle()
            return
        }
        val now = System.nanoTime()
        if (DecoderStallGuard.shouldRecover(
                hasReadyFrame = frameReady,
                nowNs = now,
                lastPacketNs = lastPacketNs,
                lastOutputNs = lastRenderedOutputNs,
                lastRecoveryNs = lastStallRecoveryNs,
            )
        ) {
            Log.w(TAG, "video decoder stopped producing frames while packets are still arriving")
            p.ack()
            p.recycle()
            pending.forEach { it.ack(); it.recycle() }
            pending.clear()
            pendingBytes = 0
            releaseCodec()
            needKey = true
            lastStallRecoveryNs = now
            askKeyframe(force = true)
            return
        }
        lastPacketNs = now
        val c = config
        val wantHdr = p.colorHdr?.isHdr10 == true
        val changed = c == null || codec == null || c.first != p.codec ||
            (p.key && (c.second != p.width || c.third != p.height || wantHdr != activeHdr || csdHash(p) != activeCsdHash))
        if (!changed && p.key && !sync.enabled && frameReady && pending.isNotEmpty() &&
            (backlogSoftExpired(now) || DecoderQueueBudget.isFull(pending.size, decoding.size, false, targetFps))
        ) {
            // 机会性新关键帧直跳：已有新 IDR 到达时直接确认并跳过陈旧未喂帧，无需 mc.flush() 也不会触发关键帧风暴
            dropDecodeCount += pending.size
            pending.forEach { it.ack(); it.recycle() }
            pending.clear()
            pendingBytes = 0
        } else if (!changed && (backlogHardExpired(now) ||
                DecoderQueueBudget.isHardFull(pending.size, decoding.size, sync.enabled, targetFps) ||
                pendingBytes + p.length > MAX_PENDING_BYTES)
        ) {
            discardBacklog()
            if (!p.key) {
                p.ack()
                p.recycle()
                askKeyframe(force = true)
                return
            }
        }
        if (changed || codec == null) {
            val av1MissingHdr = p.codec == Codec.AV1 && run {
                val (bytes, off, len) = p.payloadBytes()
                !Av1Obu.hasSequenceHeader(bytes, off, len)
            }
            if (!p.key || av1MissingHdr) {
                p.ack()
                p.recycle()
                needKey = true
                askKeyframe(force = p.key)
                return
            }
            if (!fits(p.codec, p.width, p.height)) {
                Log.w(TAG, "${p.codec.label} ${p.width}x${p.height} is beyond what ${decoderInfo(p.codec)?.name} supports")
                onTooLarge(p.codec, p.width, p.height)
            }
            if (!configure(p)) {
                p.ack()
                p.recycle()
                return
            }
        }
        if (needKey) {
            if (!p.key) {
                p.ack()
                p.recycle()
                askKeyframe()
                return
            }
            needKey = false
        }
        p.decodeDeadlineNs = p.receivedAtNs + 500_000_000L
        pending.addLast(p)
        pendingBytes += p.length
        if (sync.enabled) {
            sync.onVideo(p.ptsUs, now, decodeAvgNs)
            // 音画同步模式下主动等待播放时钟：入队即确认，避免被误判为网络拥塞
            p.ack()
        }
        feed()
    }

    private fun backlogSoftExpired(now: Long): Boolean =
        frameReady && !sync.enabled && pending.firstOrNull()?.let {
            DecoderQueueBudget.isExpired(now - it.receivedAtNs, targetFps)
        } == true

    private fun backlogHardExpired(now: Long): Boolean =
        frameReady && !sync.enabled && pending.firstOrNull()?.let {
            DecoderQueueBudget.isHardExpired(now - it.receivedAtNs, targetFps)
        } == true

    private fun discardBacklog() {
        Log.w(TAG, "flushing stale video backlog: ${pending.size} waiting, ${decoding.size} in codec")
        dropDecodeCount += pending.size + decoding.size
        pending.forEach { it.ack(); it.recycle() }
        pending.clear()
        pendingBytes = 0
        decoding.clear()
        freeInputs.clear()
        pendingPresent.clear()
        needKey = true
        awaitingPostFlushFrame = true
        lastFlushNs = System.nanoTime()

        val mc = codec ?: return
        try {
            activeCallback?.resetOutput()
            mc.flush()
            mc.start()
        } catch (e: Exception) {
            Log.w(TAG, "flush failed, falling back to releaseCodec: $e")
            releaseCodec()
        }
    }

    private fun feed() {
        handler.removeCallbacks(feedTask)
        val mc = codec ?: return
        val nowNs = System.nanoTime()
        if (backlogHardExpired(nowNs)) {
            discardBacklog()
            askKeyframe(force = true)
            return
        }
        val catchUp = !sync.enabled && frameReady &&
            (backlogSoftExpired(nowNs) || DecoderQueueBudget.isFull(pending.size, decoding.size, false, targetFps))
        val maxInCodec = when {
            sync.enabled -> DecoderQueueBudget.MAX_DECODING
            catchUp -> DecoderQueueBudget.MAX_CATCHUP_DECODING
            else -> DecoderQueueBudget.MAX_LOW_LATENCY_DECODING
        }
        while (pending.isNotEmpty() && freeInputs.isNotEmpty() && decoding.size < maxInCodec) {
            val first = pending.first()
            if (sync.enabled && frameReady) {
                val now = System.nanoTime()
                // 等待期间音频可能停了或重新缓冲，以最新播放时钟为准。
                val dueNs = minOf(first.decodeDeadlineNs, sync.decodeTimeNs(first.ptsUs, now, decodeAvgNs))
                val waitNs = dueNs - now
                if (waitNs > 1_000_000) {
                    handler.postDelayed(feedTask, (waitNs / 1_000_000).coerceAtMost(20))
                    return
                }
            }
            val idx = freeInputs.removeFirst()
            val buf: ByteBuffer? = try {
                mc.getInputBuffer(idx)
            } catch (_: IllegalStateException) {
                null
            }
            if (buf == null) {
                // flush() 后 Binder 队列里可能仍残留旧的 input buffer index：跳过即可，不要误判为解码器致命故障
                continue
            }
            val p = pending.removeFirst()
            pendingBytes -= p.length
            try {
                buf.clear()
                if (buf.capacity() < p.length) {
                    throw IllegalStateException("frame of ${p.length} bytes doesn't fit the ${buf.capacity()} byte input buffer")
                }
                val direct = p.directBuf
                if (direct != null) {
                    val dup = direct.duplicate()
                    dup.limit(p.offset + p.length)
                    dup.position(p.offset)
                    buf.put(dup)
                } else {
                    buf.put(p.data, p.offset, p.length)
                }
                decoding[p.ptsUs] = FrameTiming(p.receivedAtNs, System.nanoTime())
                awaitingPostFlushFrame = false
                mc.queueInputBuffer(idx, 0, p.length, p.ptsUs, if (p.key) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0)
            } catch (e: Exception) {
                Log.w(TAG, "can't queue a frame: $e")
                p.ack()
                p.recycle()
                fail("queue: $e")
                return
            }
            p.recycle()
            p.ack()
        }
    }

    private fun fail(why: String) {
        releaseCodec()
        pending.forEach { it.ack(); it.recycle() }
        pending.clear()
        needKey = true
        onError(why)
        askKeyframe(force = true)
    }

    private fun applyHdr10(fmt: MediaFormat, hdr: Media.ColorHdr) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N) return
        fmt.setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT2020)
        fmt.setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_ST2084)
        fmt.setInteger(
            MediaFormat.KEY_COLOR_RANGE,
            if (hdr.fullRange) MediaFormat.COLOR_RANGE_FULL else MediaFormat.COLOR_RANGE_LIMITED,
        )
        // CTA-861.3 Static Metadata Type 1（25 字节，BT.2020 原色 + D65 白点 + Mastering/CLL/FALL）
        val info = ByteBuffer.allocate(25).order(java.nio.ByteOrder.LITTLE_ENDIAN).apply {
            put(0) // descriptor id = 0 (Type 1)
            // BT.2020 primaries (0.00002 units): R(0.708,0.292) G(0.170,0.797) B(0.131,0.046) W(0.3127,0.3290)
            putShort(35400.toShort()); putShort(14600.toShort())
            putShort(8500.toShort()); putShort(39850.toShort())
            putShort(6550.toShort()); putShort(2300.toShort())
            putShort(15635.toShort()); putShort(16450.toShort())
            putShort(hdr.maxMasteringNits.coerceIn(100, 10000).toShort())
            putShort(50.toShort()) // min mastering luminance = 0.005 nits (0.0001 units)
            putShort(hdr.maxCll.coerceIn(0, 10000).toShort())
            putShort(hdr.maxFall.coerceIn(0, 10000).toShort())
            flip()
        }
        fmt.setByteBuffer(MediaFormat.KEY_HDR_STATIC_INFO, info)
    }

    private fun configure(p: VideoPacket): Boolean {
        pending.forEach { it.ack(); it.recycle() }
        pending.clear()
        releaseCodec()
        val s = surface ?: return false
        // MediaFormat(MediaFormat) is API 29+. Build each variant from the
        // same recipe so Android 7–9 never calls that constructor.
        val parameterSets = csd(p)
        fun basic(hdr: Media.ColorHdr? = null) = MediaFormat.createVideoFormat(p.codec.mime, p.width, p.height).apply {
            setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, (p.width * p.height * 3 / 2).coerceAtLeast(p.length * 2))
            setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
            setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
            setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
            parameterSets.forEachIndexed { i, b -> setByteBuffer("csd-$i", ByteBuffer.wrap(b)) }
            if (hdr != null && hdr.isHdr10) applyHdr10(this, hdr)
        }
        fun lowLatency(hdr: Media.ColorHdr? = null) = basic(hdr).apply {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
            setInteger(MediaFormat.KEY_PRIORITY, 0)
            // 提示硬件解码器拉满工作频率（高通 Venus / 联发科等芯片显著降低 90/120fps 单帧解码耗时）
            setInteger(MediaFormat.KEY_OPERATING_RATE, Short.MAX_VALUE.toInt())
            // 各家芯片自己的低延迟开关（不认识的键会被忽略），与 Moonlight 相同
            setInteger("vendor.qti-ext-dec-low-latency.enable", 1)
            setInteger("vendor.qti-ext-dec-picture-order.enable", 1)
            setInteger("vendor.hisi-ext-low-latency-video-dec.video-scene-for-low-latency-req", 1)
            setInteger("vendor.rtc-ext-dec-low-latency.enable", 1)
            // 不设置 vendor.mtk.ext.vdec.waitkeyframeforplay=0：联发科 c2.mtk.av1.decoder.lowlatency 关闭等待关键帧后
            // 一旦首帧或切换后遇到无有效参考的帧会持续解出粉红/灰色马赛克花屏且在无限 GOP 下无法自愈
            setInteger("vendor.sec-dec-output.buffers.usage.notsync", 1)
            setInteger("vendor.low-latency.enable", 1)
        }
        val hdrMeta = p.colorHdr?.takeIf { it.isHdr10 && Build.VERSION.SDK_INT >= Build.VERSION_CODES.N }
        val candidates: List<Triple<MediaFormat, Boolean, Boolean>> = when {
            hdrMeta != null && !lowLatencyBroken -> listOf(
                Triple(lowLatency(hdrMeta), true, true),
                Triple(basic(hdrMeta), false, true),
                Triple(lowLatency(null), true, false),
                Triple(basic(null), false, false),
            )
            hdrMeta != null -> listOf(
                Triple(basic(hdrMeta), false, true),
                Triple(basic(null), false, false),
            )
            !lowLatencyBroken -> listOf(
                Triple(lowLatency(null), true, false),
                Triple(basic(null), false, false),
            )
            else -> listOf(Triple(basic(null), false, false))
        }
        val name = decoderInfo(p.codec)?.name
        for ((f, isLowLat, isHdr) in candidates) {
            val mc = try {
                // 与判断尺寸用的是同一个解码器
                name?.let { runCatching { MediaCodec.createByCodecName(it) }.getOrNull() }
                    ?: MediaCodec.createDecoderByType(p.codec.mime)
            } catch (e: Exception) {
                Log.w(TAG, "no ${p.codec.mime} decoder: $e")
                onError("no ${p.codec.label} decoder")
                return false
            }
            try {
                val cb = Callback(mc)
                mc.setCallback(cb, handler)
                mc.configure(f, s, null, 0)
                mc.setOnFrameRenderedListener(
                    { rendered, presentationTimeUs, nanoTime ->
                        frameRendered(rendered, presentationTimeUs, nanoTime)
                    },
                    handler,
                )
                if (choreographer == null) {
                    choreographer = runCatching { Choreographer.getInstance() }.getOrNull()
                }
                mc.start()
                codec = mc
                activeCallback = cb
                activeLowLatency = isLowLat
                activeCsdHash = csdHash(p)
                config = Triple(p.codec, p.width, p.height)
                activeHdr = isHdr
                onHdrChanged(isHdr)
                freeInputs.clear()
                active = DecoderStats(p.codec, mc.name, runCatching { isHardware(mc.codecInfo) }.getOrDefault(false), null)
                statsAt = 0L
                onStats(active)
                val tags = buildList {
                    if (isLowLat) add("low latency")
                    if (isHdr) add("HDR10")
                }.joinToString(", ")
                Log.i(TAG, "decoder ${mc.name} started: ${p.codec.label} ${p.width}x${p.height}${if (tags.isNotEmpty()) " ($tags)" else ""}")
                scheduleFirstFrameWatchdog(mc)
                return true
            } catch (e: Exception) {
                Log.w(TAG, "can't start ${mc.name}: $e")
                runCatching { mc.release() }
            }
        }
        onError("can't start the ${p.codec.label} decoder")
        return false
    }

    private fun csdHash(p: VideoPacket): Int {
        val (bytes, off, len) = p.payloadBytes()
        var h = 1
        for (r in AnnexB.split(bytes, off, len)) {
            val t = bytes[r.first].toInt()
            val isParam = when (p.codec) {
                Codec.H264 -> (t and 0x1F) == 7 || (t and 0x1F) == 8
                Codec.H265 -> { val nt = (t ushr 1) and 0x3F; nt == 32 || nt == 33 || nt == 34 }
                Codec.AV1 -> false
            }
            if (isParam) {
                for (i in r) h = 31 * h + bytes[i].toInt()
            }
        }
        return h
    }

    private fun cancelFirstFrameWatchdog() {
        firstFrameWatchdog?.let { handler.removeCallbacks(it) }
        firstFrameWatchdog = null
    }

    private fun scheduleFirstFrameWatchdog(expected: MediaCodec) {
        cancelFirstFrameWatchdog()
        if (frameReady) return
        val task = Runnable {
            firstFrameWatchdog = null
            if (released || frameReady || codec !== expected) return@Runnable
            if (activeLowLatency && !lowLatencyBroken) {
                Log.w(TAG, "no first frame within 2.5s on low-latency ${expected.name}; falling back to standard decoder config")
                lowLatencyBroken = true
                releaseCodec()
                needKey = true
                askKeyframe(force = true)
            } else {
                Log.w(TAG, "no first frame within 2.5s on ${expected.name}; re-requesting keyframe")
                needKey = true
                askKeyframe(force = true)
                scheduleFirstFrameWatchdog(expected)
            }
        }
        firstFrameWatchdog = task
        handler.postDelayed(task, 2_500L)
    }

    private fun releaseCodec() {
        cancelFirstFrameWatchdog()
        handler.removeCallbacks(feedTask)
        activeCallback?.resetOutput()
        activeCallback = null
        activeCsdHash = 0
        activeLowLatency = false
        awaitingPostFlushFrame = false
        lastRenderedOutputNs = 0L
        lastPacketNs = 0L
        pendingBytes = 0
        decoding.clear()
        pendingPresent.clear()
        decodeAvgNs = 0
        receiveToDecodeAvgNs = 0
        decodeWindow.clear()
        recvToDecodeWindow.clear()
        presentWindow.clear()
        resetCadence()
        if (activeHdr) {
            activeHdr = false
            onHdrChanged(false)
        }
        if (active != null) {
            active = null
            onStats(null)
        }
        val mc = codec ?: return
        codec = null
        config = null
        freeInputs.clear()
        runCatching { mc.stop() }
        runCatching { mc.release() }
    }

    private fun resetCadence() {
        lastPresentedNs = 0L
        frameGaps.clear()
        renderedCount = 0
        renderedWindowStartNs = 0L
        renderedFps = null
    }

    private fun frameRendered(rendered: MediaCodec, presentationTimeUs: Long = -1L, nanoTime: Long = 0L) {
        if (rendered !== codec) return
        val now = if (nanoTime > 0L) nanoTime else System.nanoTime()
        if (presentationTimeUs >= 0L) {
            val decodeOutNs = pendingPresent.remove(presentationTimeUs)
            if (decodeOutNs != null && now >= decodeOutNs) {
                val presentMs = (now - decodeOutNs) / 1_000_000f
                if (presentMs <= 500f) presentWindow.push(presentMs)
            }
            if (now > lastPresentedNs) {
                if (lastPresentedNs == 0L) {
                    renderedWindowStartNs = now
                } else {
                    frameGaps.push((now - lastPresentedNs) / 1_000_000f)
                    renderedCount++
                }
                lastPresentedNs = now
            }
            val elapsedNs = now - renderedWindowStartNs
            if (elapsedNs >= 1_000_000_000L) {
                renderedFps = renderedCount * 1_000_000_000f / elapsedNs
                renderedCount = 0
                renderedWindowStartNs = now
            }
        }
        if (frameReady) {
            activeCallback?.onSlotFreed()
            return
        }
        cancelFirstFrameWatchdog()
        frameReady = true
        onFrameReady(true)
        activeCallback?.onSlotFreed()
    }

    private fun pruneStalePresent(nowNs: Long) {
        if (pendingPresent.isEmpty()) return
        val it = pendingPresent.entries.iterator()
        while (it.hasNext()) {
            val e = it.next()
            if (nowNs - e.value > PRESENT_STALE_NS) {
                it.remove()
            } else {
                break
            }
        }
    }

    private fun recordPendingPresent(ptsUs: Long, decodeOutNs: Long) {
        pruneStalePresent(decodeOutNs)
        if (pendingPresent.size >= 32) {
            val oldest = pendingPresent.keys.firstOrNull()
            if (oldest != null) pendingPresent.remove(oldest)
        }
        pendingPresent[ptsUs] = decodeOutNs
    }

    private fun publishDecoderStats(force: Boolean = false) {
        val a = active ?: return
        val at = SystemClock.elapsedRealtime()
        if (!force && at - statsAt < STATS_EVERY_MS) return
        statsAt = at
        val decSummary = decodeWindow.summary()
        val r2dSummary = recvToDecodeWindow.summary()
        val presentSummary = presentWindow.summary()
        val dropDec = dropDecodeCount
        val dropExp = dropRenderExpiredCount
        dropDecodeCount = 0
        dropRenderExpiredCount = 0
        onStats(
            a.copy(
                decodeMs = if (decodeAvgNs > 0L) decodeAvgNs / 1_000_000f else null,
                receiveToDecodeMs = if (receiveToDecodeAvgNs > 0L) receiveToDecodeAvgNs / 1_000_000f else null,
                decodeP50Ms = decSummary?.p50,
                decodeP95Ms = decSummary?.p95,
                recvToDecodeP50Ms = r2dSummary?.p50,
                recvToDecodeP95Ms = r2dSummary?.p95,
                presentP50Ms = presentSummary?.p50,
                presentP95Ms = presentSummary?.p95,
                renderedFps = renderedFps,
                frameGapP95Ms = frameGaps.summary()?.p95,
                dropDecode = dropDec,
                dropRenderExpired = dropExp,
            ),
        )
    }

    private inner class Callback(private val mc: MediaCodec) : MediaCodec.Callback() {
        private var submittedFirstFrame = false
        private var nextOutput: Int? = null
        private var nextOutputPtsUs: Long = 0L
        private var nextOutputDecodeNs: Long = 0L
        private var nextOutputSyncPresentNs: Long = 0L
        private var vsyncPosted = false
        private val renderLatest = Runnable { releaseLatest(useImmediate = !sync.enabled) }
        private val vsyncCallback = Choreographer.FrameCallback {
            vsyncPosted = false
            releaseLatest(useImmediate = !sync.enabled)
        }

        fun resetOutput() {
            handler.removeCallbacks(renderLatest)
            if (vsyncPosted) {
                choreographer?.removeFrameCallback(vsyncCallback)
                vsyncPosted = false
            }
            val index = nextOutput ?: return
            nextOutput = null
            if (mc === codec) {
                runCatching { mc.releaseOutputBuffer(index, false) }
            }
        }

        /** SurfaceFlinger 消费完一帧释放出 BLASTBufferQueue 槽位时，立即把挂起的最新帧送上屏 */
        fun onSlotFreed() {
            if (nextOutput == null || mc !== codec) return
            val now = System.nanoTime()
            pruneStalePresent(now)
            val limit = if (sync.enabled) MAX_SYNC_RENDER_INFLIGHT else MAX_RENDER_INFLIGHT
            if (pendingPresent.size < limit) {
                releaseLatest(useImmediate = !sync.enabled)
            }
        }

        private fun releaseLatest(useImmediate: Boolean) {
            val index = nextOutput ?: return
            val ptsUs = nextOutputPtsUs
            val decodeOutNs = nextOutputDecodeNs
            val syncPresentNs = nextOutputSyncPresentNs
            nextOutput = null
            handler.removeCallbacks(renderLatest)
            if (vsyncPosted) {
                vsyncPosted = false
                choreographer?.removeFrameCallback(vsyncCallback)
            }
            if (mc !== codec) return
            try {
                recordPendingPresent(ptsUs, decodeOutNs)
                if (useImmediate) {
                    mc.releaseOutputBuffer(index, true)
                } else {
                    mc.releaseOutputBuffer(index, syncPresentNs)
                }
                lastRenderedOutputNs = System.nanoTime()
            } catch (e: Exception) {
                if (isStaleBufferAfterFlush(e)) {
                    Log.w(TAG, "ignoring stale output buffer after flush: $e")
                    return
                }
                Log.w(TAG, "releaseOutputBuffer: $e")
                fail("render: $e")
            }
        }

        private fun schedulePendingRelease() {
            val ch = choreographer
            if (ch != null) {
                if (!vsyncPosted) {
                    vsyncPosted = true
                    ch.postFrameCallback(vsyncCallback)
                }
            } else {
                handler.removeCallbacks(renderLatest)
                handler.post(renderLatest)
            }
        }

        override fun onInputBufferAvailable(codec: MediaCodec, index: Int) {
            if (codec !== this@VideoDecoder.codec) return
            freeInputs.addLast(index)
            feed()
        }

        override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
            if (codec !== this@VideoDecoder.codec) return
            // flush() 后 Binder 队列里可能残留 flush 前排队的旧 output buffer 回调：
            // 在送入新关键帧前不可能有合法新输出，直接丢弃，避免抛 "client does not own the buffer" 误杀解码器。
            if (awaitingPostFlushFrame) return
            try {
                val now = System.nanoTime()
                val render = info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0 &&
                    (info.size > 0 || info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM == 0)
                if (render) {
                    val frameAgeNs = decoding.remove(info.presentationTimeUs)?.let { timing ->
                        val decNs = (now - timing.queuedNs).coerceAtLeast(0L)
                        val r2dNs = (now - timing.receivedNs).coerceAtLeast(0L)
                        decodeAvgNs = average(decodeAvgNs, decNs)
                        receiveToDecodeAvgNs = average(receiveToDecodeAvgNs, r2dNs)
                        decodeWindow.push(decNs / 1_000_000f)
                        recvToDecodeWindow.push(r2dNs / 1_000_000f)
                        publishDecoderStats()
                        r2dNs
                    } ?: 0L
                    // 无 B 帧实时流按 PTS 单调输出：回收因硬解内部丢帧或 PTS 微调滞留的旧槽位，防止 decoding 泄漏占满上限
                    if (decoding.isNotEmpty()) {
                        val it = decoding.entries.iterator()
                        while (it.hasNext()) {
                            val e = it.next()
                            if (e.key <= info.presentationTimeUs || now - e.value.queuedNs > 500_000_000L) {
                                it.remove()
                            }
                        }
                    }
                    // 一级软追赶（快解跳渲）：积压期间保参考链全速解码并跳过旧帧上屏，零 flush / 零关键帧风暴追平实时画面
                    val skipRenderForCatchUp = !sync.enabled && frameReady && lastRenderedOutputNs != 0L &&
                        DecoderQueueBudget.skipForCatchUp(pending.size, frameAgeNs, now - lastRenderedOutputNs, targetFps)
                    if (skipRenderForCatchUp) {
                        dropRenderExpiredCount++
                        codec.releaseOutputBuffer(index, false)
                        onDecodedFrame()
                        feed()
                        return
                    }
                    pruneStalePresent(now)
                    val previous = nextOutput
                    if (previous != null) {
                        dropRenderExpiredCount++
                        codec.releaseOutputBuffer(previous, false)
                        nextOutput = null
                    }
                    val limit = if (sync.enabled) MAX_SYNC_RENDER_INFLIGHT else MAX_RENDER_INFLIGHT
                    if (!frameReady) {
                        // 首帧立刻上屏，零等待
                        recordPendingPresent(info.presentationTimeUs, now)
                        codec.releaseOutputBuffer(index, true)
                        lastRenderedOutputNs = now
                    } else if (pendingPresent.size < limit) {
                        // BLASTBufferQueue 有余量：低延迟模式立刻直投当前最近一次 VSync（不再多等一帧 Choreographer）
                        recordPendingPresent(info.presentationTimeUs, now)
                        if (sync.enabled) {
                            codec.releaseOutputBuffer(index, sync.renderTimeNs(info.presentationTimeUs, now))
                        } else {
                            codec.releaseOutputBuffer(index, true)
                        }
                        lastRenderedOutputNs = now
                    } else {
                        // BLASTBufferQueue 已接近上限：只保留最新一帧，绝不刷爆 6 帧队列导致 +100ms 堆积；
                        // 一旦 frameRendered 释放槽位或下一 VSync 到来立即呈像
                        nextOutput = index
                        nextOutputPtsUs = info.presentationTimeUs
                        nextOutputDecodeNs = now
                        nextOutputSyncPresentNs = if (sync.enabled) sync.renderTimeNs(info.presentationTimeUs, now) else now
                        schedulePendingRelease()
                    }
                    onDecodedFrame()
                } else {
                    codec.releaseOutputBuffer(index, false)
                }
                if (render && !submittedFirstFrame) {
                    submittedFirstFrame = true
                    // 部分机型硬解器会漏发 OnFrameRenderedListener 回调，统一做 300ms 兜底揭幕
                    if (!frameReady) {
                        handler.postDelayed({ frameRendered(codec) }, 300)
                    }
                }
                feed()
            } catch (e: Exception) {
                if (isStaleBufferAfterFlush(e)) {
                    Log.w(TAG, "ignoring stale output buffer after flush: $e")
                    return
                }
                Log.w(TAG, "releaseOutputBuffer: $e")
                fail("render: $e")
            }
        }

        override fun onError(codec: MediaCodec, e: MediaCodec.CodecException) {
            if (codec !== this@VideoDecoder.codec) return
            if (activeLowLatency) {
                lowLatencyBroken = true
            }
            Log.w(TAG, "decoder error: ${e.diagnosticInfo}")
            fail("decoder error ${e.diagnosticInfo}")
        }

        override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) {}
    }

    private fun isStaleBufferAfterFlush(e: Exception): Boolean {
        if (lastFlushNs == 0L || System.nanoTime() - lastFlushNs > 500_000_000L) return false
        val msg = e.message ?: return false
        return msg.contains("does not own the buffer", ignoreCase = true) ||
            msg.contains("not owned", ignoreCase = true)
    }

    private fun average(previous: Long, interval: Long): Long =
        if (previous == 0L) interval else previous + (interval - previous) / 10

    companion object {
        private const val TAG = "airhand"
        private const val MAX_PENDING_BYTES = 64 * 1024 * 1024
        /** 低延迟模式 BLASTBufferQueue 最大允许在途呈像帧数（远低于系统 6 帧硬上限，彻底杜绝堆积报错） */
        private const val MAX_RENDER_INFLIGHT = 2
        /** 音画同步模式最大允许在途呈像帧数（防止突发刷爆 BLASTBufferQueue） */
        private const val MAX_SYNC_RENDER_INFLIGHT = 3
        /** 若个别机型偶发丢失 OnFrameRendered 回调，超过该时长自动回收在途计数防止假阻塞 */
        private const val PRESENT_STALE_NS = 120_000_000L
        /** 前台冷启动等 Surface 挂载期间缓存首段 GOP（IDR + 后续增量帧）的上限，挂载后立即回放避免重复要关键帧 */
        private const val PRE_SURFACE_MAX_FRAMES = 16
        private const val PRE_SURFACE_MAX_BYTES = 8 * 1024 * 1024L
        private const val PRE_SURFACE_MAX_AGE_NS = 1_500_000_000L

        /** [onStats] 最多多久报一次 */
        private const val STATS_EVERY_MS = 500L

        /** 从关键帧里取出参数集，作为 csd-0 / csd-1（有的解码器只认这种方式） */
        fun csd(p: VideoPacket): List<ByteArray> {
            val (bytes, off, len) = p.payloadBytes()
            val nals = AnnexB.split(bytes, off, len)
            val start = byteArrayOf(0, 0, 0, 1)
            fun nal(r: IntRange) = start + bytes.copyOfRange(r.first, r.last + 1)
            return when (p.codec) {
                Codec.H264 -> {
                    val sps = nals.firstOrNull { (bytes[it.first].toInt() and 0x1f) == 7 }
                    val pps = nals.firstOrNull { (bytes[it.first].toInt() and 0x1f) == 8 }
                    if (sps != null && pps != null) listOf(nal(sps), nal(pps)) else emptyList()
                }
                Codec.H265 -> {
                    val ps = nals.filter { ((bytes[it.first].toInt() shr 1) and 0x3f) in 32..34 }
                    if (ps.size >= 3) listOf(ps.fold(ByteArray(0)) { acc, r -> acc + nal(r) }) else emptyList()
                }
                Codec.AV1 -> emptyList()
            }
        }

        private val infos: List<MediaCodecInfo> by lazy {
            runCatching { MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.toList() }.getOrDefault(emptyList())
        }

        /** 解码各种格式用的解码器：优先声明 FEATURE_LowLatency 的硬件解码器，其次任意硬件解码器，最后软件兜底 */
        private val decoders: Map<Codec, Pair<MediaCodecInfo, String>?> by lazy {
            Codec.entries.associateWith { c ->
                val all = infos.mapNotNull { i ->
                    if (i.isEncoder) return@mapNotNull null
                    val type = i.supportedTypes.firstOrNull { it.equals(c.mime, ignoreCase = true) } ?: return@mapNotNull null
                    val regular = runCatching {
                        val caps = i.getCapabilitiesForType(type)
                        !caps.isFeatureRequired(MediaCodecInfo.CodecCapabilities.FEATURE_SecurePlayback) &&
                            !caps.isFeatureRequired(MediaCodecInfo.CodecCapabilities.FEATURE_TunneledPlayback)
                    }.getOrDefault(false)
                    if (regular) i to type else null
                }
                val lowLatencyHw = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    all.firstOrNull { (info, type) ->
                        isHardware(info) && runCatching {
                            info.getCapabilitiesForType(type)
                                .isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
                        }.getOrDefault(false)
                    }
                } else null
                lowLatencyHw ?: all.firstOrNull { isHardware(it.first) } ?: all.firstOrNull()
            }
        }

        fun decoderInfo(c: Codec): MediaCodecInfo? = decoders[c]?.first

        /** 本机解码器支不支持这个尺寸（不知道时算支持）。有的解码器要求 16 对齐，对齐之后也试一次 */
        fun fits(c: Codec, w: Int, h: Int): Boolean {
            val (info, type) = decoders[c] ?: return true
            val caps = runCatching { info.getCapabilitiesForType(type).videoCapabilities }.getOrNull() ?: return true
            fun ok(a: Int, b: Int) = runCatching { caps.isSizeSupported(a, b) }.getOrDefault(false)
            return ok(w, h) || ok((w + 15) / 16 * 16, (h + 15) / 16 * 16)
        }

        /** 对方屏幕 `w`×`h`：本机解码器放得下的短边上限（放得下 `maxShort` 时原样返回，0 = 不限） */
        fun fitMaxShort(c: Codec, w: Int, h: Int, maxShort: Int): Int = VideoFit.maxShort(w, h, maxShort) { a, b -> fits(c, a, b) }

        /** 本机能硬件解码的格式（H.264 只要有解码器就算） */
        val decodable: List<Codec> by lazy {
            Codec.entries.filter { c ->
                infos.any { i ->
                    !i.isEncoder && i.supportedTypes.any { it.equals(c.mime, ignoreCase = true) } &&
                        (c == Codec.H264 || isHardware(i))
                }
            }.ifEmpty { listOf(Codec.H264) }
        }

        fun isHardware(i: MediaCodecInfo): Boolean =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) i.isHardwareAccelerated
            else !i.name.startsWith("OMX.google.") && !i.name.startsWith("c2.android.")
    }
}

/** 滑动窗口分位数计算器（最近 [cap] 个样本，精确输出 P50 / P95）。 */
internal class PercentileWindow(private val cap: Int = 120) {
    private val ring = FloatArray(cap.coerceAtLeast(1))
    private var size = 0
    private var head = 0

    fun push(value: Float) {
        if (!value.isFinite() || value < 0f) return
        ring[head] = value
        head = (head + 1) % ring.size
        if (size < ring.size) size++
    }

    fun clear() {
        size = 0
        head = 0
    }

    fun summary(): StageMetric? {
        if (size == 0) return null
        val sorted = FloatArray(size)
        for (i in 0 until size) sorted[i] = ring[i]
        sorted.sort()
        return StageMetric(
            p50 = percentile(sorted, 0.50f),
            p95 = percentile(sorted, 0.95f),
        )
    }

    private fun percentile(sorted: FloatArray, q: Float): Float {
        if (sorted.size == 1) return sorted[0]
        val idx = ((sorted.size - 1) * q).roundToInt().coerceIn(0, sorted.lastIndex)
        return sorted[idx]
    }
}

/**
 * 两级排队预算管控：
 * * 一级软阈值（6~12 帧 / 90~180ms）：触发快解并发（<=8 帧）与旧帧跳过上屏（releaseOutputBuffer(..., false)），
 *   零 `mc.flush()` / 零关键帧风暴在十几毫秒内无损追平；
 * * 二级硬阈值（18~36 帧 / 320~500ms）：仅在严重断流或解码器阻塞时执行兜底 flush 并重请关键帧。
 */
internal object DecoderQueueBudget {
    const val MAX_DECODING = 12
    const val MAX_LOW_LATENCY_DECODING = 4
    const val MAX_CATCHUP_DECODING = 8
    private const val MAX_SYNC_PENDING = 120

    // 追帧时也要定期提交画面，避免高刷设备积压几帧就连续 100ms 不更新。
    fun skipForCatchUp(pending: Int, ageNs: Long, sinceOutputNs: Long, targetFps: Int): Boolean {
        val frameNs = 1_000_000_000L / targetFps.coerceIn(30, 120)
        return pending > 0 && (pending >= 2 || ageNs >= 2 * frameNs) &&
            sinceOutputNs < frameNs + frameNs / 2
    }

    fun maxLowLatencyInflight(targetFps: Int): Int {
        val fps = targetFps.coerceAtLeast(30)
        return ((fps * 120L + 999L) / 1000L).toInt().coerceIn(6, 12)
    }

    fun maxHardLowLatencyInflight(targetFps: Int): Int {
        val fps = targetFps.coerceAtLeast(30)
        return ((fps * 350L + 999L) / 1000L).toInt().coerceIn(18, 36)
    }

    fun isFull(pending: Int, decoding: Int, syncEnabled: Boolean, targetFps: Int): Boolean =
        if (syncEnabled) pending >= MAX_SYNC_PENDING
        else pending + decoding >= maxLowLatencyInflight(targetFps)

    fun isHardFull(pending: Int, decoding: Int, syncEnabled: Boolean, targetFps: Int): Boolean =
        if (syncEnabled) pending >= MAX_SYNC_PENDING
        else pending + decoding >= maxHardLowLatencyInflight(targetFps)

    fun isExpired(ageNs: Long, targetFps: Int): Boolean {
        val fps = targetFps.coerceAtLeast(1)
        val budgetNs = (3_500_000_000L / fps).coerceIn(90_000_000L, 180_000_000L)
        return ageNs >= budgetNs
    }

    fun isHardExpired(ageNs: Long, targetFps: Int): Boolean {
        val fps = targetFps.coerceAtLeast(1)
        val budgetNs = (10_000_000_000L / fps).coerceIn(320_000_000L, 500_000_000L)
        return ageNs >= budgetNs
    }
}

/** Recover only when the session was rendering, video packets remain active, and decoder output has gone stale. */
internal object DecoderStallGuard {
    private const val PACKET_RECENT_NS = 500_000_000L
    private const val OUTPUT_STALL_NS = 1_500_000_000L
    private const val RECOVERY_COOLDOWN_NS = 5_000_000_000L

    fun shouldRecover(
        hasReadyFrame: Boolean,
        nowNs: Long,
        lastPacketNs: Long,
        lastOutputNs: Long,
        lastRecoveryNs: Long,
    ): Boolean {
        if (!hasReadyFrame || nowNs < lastPacketNs || nowNs < lastOutputNs) return false
        if (lastPacketNs == 0L || lastOutputNs == 0L) return false
        if (nowNs - lastPacketNs > PACKET_RECENT_NS) return false
        if (nowNs - lastOutputNs < OUTPUT_STALL_NS) return false
        return lastRecoveryNs == 0L || nowNs - lastRecoveryNs >= RECOVERY_COOLDOWN_NS
    }
}

/** Annex-B 码流（起始码分隔的 NAL 单元） */
object AnnexB {
    /** 各个 NAL 单元（不含起始码）在 `data` 里的范围 */
    fun split(data: ByteArray, offset: Int, length: Int): List<IntRange> {
        val out = ArrayList<IntRange>()
        val end = offset + length
        var start = -1
        var i = offset
        while (i + 2 < end) {
            if (data[i].toInt() == 0 && data[i + 1].toInt() == 0 && data[i + 2].toInt() == 1) {
                if (start >= 0) {
                    var e = i
                    while (e > start && data[e - 1].toInt() == 0) e--
                    if (e > start) out += start until e
                }
                i += 3
                start = i
            } else {
                i++
            }
        }
        if (start in offset until end) out += start until end
        return out
    }
}

/** AV1 Low-Overhead Bitstream (OBU) 轻量校验：新建/重建 AV1 解码器前确认首帧携带 OBU_SEQUENCE_HEADER (type=1)。 */
internal object Av1Obu {
    private const val OBU_SEQUENCE_HEADER = 1

    fun hasSequenceHeader(data: ByteArray, offset: Int, length: Int): Boolean {
        val end = (offset + length).coerceAtMost(data.size)
        var i = offset.coerceAtLeast(0)
        while (i < end) {
            val header = data[i].toInt() and 0xFF
            if (header and 0x80 != 0) return false // obu_forbidden_bit must be 0
            val obuType = (header ushr 3) and 0x0F
            if (obuType == OBU_SEQUENCE_HEADER) return true
            val hasExt = (header and 0x04) != 0
            val hasSize = (header and 0x02) != 0
            i++
            if (hasExt) {
                if (i >= end) return false
                i++
            }
            if (!hasSize) return false
            // leb128 obu_size
            var size = 0L
            var shift = 0
            var more = true
            while (more) {
                if (i >= end || shift >= 56) return false
                val b = data[i++].toInt() and 0xFF
                size = size or ((b and 0x7F).toLong() shl shift)
                more = (b and 0x80) != 0
                shift += 7
            }
            if (size < 0 || size > (end - i).toLong()) return false
            i += size.toInt()
        }
        return false
    }
}
