package app.airhand.android.core

import java.nio.ByteBuffer

/**
 * Rust 核心（android/native，libairhand_android.so）的 JNI 接口。
 *
 * * 句柄：`ctlStart` / `hostStart` 返回，之后的调用都带着它，`ctlStop` / `hostStop` 之后作废；
 * * 命令和事件是 JSON 字符串（格式见 Rust 端的 `ctl::Cmd`、`host::Op` 和各个事件）；
 * * `poll*` 会阻塞（最多 `timeoutMs`），只能在后台线程调用；`ctlCall` 的 connect 也会阻塞到有结果。
 */
object Native {
    init {
        System.loadLibrary("airhand_android")
    }

    @JvmStatic external fun init(logFilter: String)
    @JvmStatic external fun setAccountLease(json: String?, sessionExpiry: Long)
    @JvmStatic external fun awaitLeaseRefreshRequest(timeoutMs: Int): Boolean
    @JvmStatic external fun protocolVersion(): Int
    /** 更新 Android 底层非 VPN 物理网络句柄（`Network.getNetworkHandle()`，0 表示清除并走系统默认路由） */
    @JvmStatic external fun setPhysicalNetwork(networkHandle: Long)
    /** 同步 Android `LinkProperties` 采集到的物理/Tailscale 活动 IP、前缀长度及局域网 IPv4 默认网关 JSON */
    @JvmStatic external fun setAndroidLinkInfo(json: String)

    /** 校验证书指纹：合法返回 null，否则返回原因（英文） */
    @JvmStatic external fun checkFingerprint(fp: String): String?

    // ── 控制端 ──
    @JvmStatic external fun ctlStart(configJson: String): Long
    /** Update the in-memory pinned-relay credential; null clears it on logout. */
    @JvmStatic external fun accountTransferRoom(token: String): String?
    @JvmStatic external fun ctlSetRelayToken(handle: Long, token: String?)
    @JvmStatic external fun ctlStop(handle: Long)
    @JvmStatic external fun ctlPollEvent(handle: Long, timeoutMs: Int): String?
    @JvmStatic external fun ctlCall(handle: Long, json: String): String
    @JvmStatic external fun ctlPollSession(handle: Long, sid: Int, timeoutMs: Int): ByteArray?
    @JvmStatic external fun ctlPollSessionBuf(handle: Long, sid: Int, buf: ByteBuffer, timeoutMs: Int): Int
    @JvmStatic external fun ctlAck(handle: Long, sid: Int, seq: Int)
    @JvmStatic external fun ctlKey(handle: Long, sid: Int, code: String, down: Boolean)
    @JvmStatic external fun ctlSendMouseMove(handle: Long, sid: Int, x: Float, y: Float)
    @JvmStatic external fun ctlSendMouseDelta(handle: Long, sid: Int, dx: Int, dy: Int)
    @JvmStatic external fun ctlSendMouseButton(handle: Long, sid: Int, button: Int, down: Boolean)
    @JvmStatic external fun ctlSendWheel(handle: Long, sid: Int, dx: Int, dy: Int)

    // ── 被控端 ──
    @JvmStatic external fun hostStart(configJson: String): Long
    @JvmStatic external fun hostStop(handle: Long)
    @JvmStatic external fun hostPollEvent(handle: Long, timeoutMs: Int): String?
    @JvmStatic external fun hostCall(handle: Long, json: String)
    @JvmStatic external fun hostTick(handle: Long): String?
    @JvmStatic external fun hostWaitWindow(handle: Long, timeoutMs: Int): Boolean

    /** `flags`：bit0 关键帧，bit1 参数集；`codec`：[Codec.id] */
    @JvmStatic external fun hostVideo(
        handle: Long, buf: ByteBuffer, offset: Int, len: Int, flags: Int,
        captureUs: Long, codec: Int, width: Int, height: Int,
    )

    @JvmStatic external fun hostAudio(handle: Long, buf: ByteBuffer, offset: Int, len: Int, captureUs: Long)

    // ── 剪贴板里的文件（见 Rust 端的 files 和 ClipFiles）：key 是对方的一个公告 ──
    /** 列出目录（`path` 是 JSON 数组）：`{"entries":[...]}` 或 `{"error":"..."}`。阻塞 */
    @JvmStatic external fun filesList(key: Long, path: String, recursive: Boolean): String
    /** 打开对方的一个文件（读的时候才取）：文件的编号，公告不在了是 0。`mtime` 不知道时是 -1 */
    @JvmStatic external fun filesOpen(key: Long, path: String, size: Long, mtime: Long): Long
    /** 从 offset 开始读进 buf 的前 len 个字节：读了多少（0 是到末尾了），出错是负数。阻塞 */
    @JvmStatic external fun filesRead(file: Long, offset: Long, buf: ByteArray, len: Int): Int
    @JvmStatic external fun filesClose(file: Long)
    /** 放进手机的剪贴板了（放不了也要说：对方在等） */
    @JvmStatic external fun filesReady(key: Long)

    /** 解析 `airhand://server?...` 配置码或纯 `host:port`，返回 JSON */
    @JvmStatic external fun parseServerInvite(input: String): String
    /** 生成标准 `airhand://server?...` 配置码，返回 JSON */
    @JvmStatic external fun formatServerInvite(addr: String, fp: String, name: String): String

    // ── 原生 SSH / SFTP / 实时探针（Tailscale / 局域网 / 公网） ──
    @JvmStatic external fun sshConnect(configJson: String): Long
    @JvmStatic external fun sshPollEvent(timeoutMs: Int): String?
    @JvmStatic external fun sshInput(sid: Long, dataB64: String): Boolean
    @JvmStatic external fun sshResize(sid: Long, cols: Int, rows: Int): Boolean
    @JvmStatic external fun sshClose(sid: Long)
    @JvmStatic external fun sshSftp(sid: Long, reqJson: String): String
    @JvmStatic external fun sshExecQuick(sid: Long, cmd: String): String
    @JvmStatic external fun sshPower(sid: Long, action: String): String
    @JvmStatic external fun sshClassifyNetwork(host: String): String
    @JvmStatic external fun sshProbeTargets(targetsJson: String): String
}
