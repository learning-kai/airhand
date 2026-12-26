package app.airhand.android.data

import android.content.Context
import android.os.Build
import android.provider.Settings as SystemSettings
import android.util.AtomicFile
import android.util.Log
import app.airhand.android.BuildConfig
import app.airhand.android.core.UpdateChannel
import app.airhand.android.core.optStringOrNull
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest

internal fun scopedAccountFile(context: Context, name: String, enabled: Boolean, userId: String?): File {
    if (!enabled) return File(context.filesDir, name)
    val digest = MessageDigest.getInstance("SHA-256")
        .digest((userId ?: "signed-out").toByteArray(Charsets.UTF_8))
        .joinToString("") { "%02x".format(it) }
    val stem = name.substringBeforeLast('.')
    val extension = name.substringAfterLast('.', "")
    val scopedName = if (extension.isEmpty()) "$stem-$digest" else "$stem-$digest.$extension"
    return File(context.filesDir, scopedName)
}

internal fun migrateLegacyAccountFileOnce(context: Context, legacy: File, target: File, markerName: String) {
    val marker = File(context.filesDir, markerName)
    if (marker.exists()) return
    if (!target.exists()) JsonFile.read(legacy)?.let { JsonFile.write(target, it) }
    JsonFile.write(marker, "done")
}

/**
 * 应用的全部数据：都是 JSON 文件，放在应用自己的数据目录（`filesDir`）里。
 * 没有别的地方存东西：卸载时系统把这个目录整个删掉；清单里也关掉了备份和设备迁移。
 */
internal object JsonFile {
    fun read(file: File): String? = try {
        if (file.exists()) String(AtomicFile(file).readFully(), Charsets.UTF_8) else null
    } catch (e: Exception) {
        Log.w("airhand", "can't read ${file.name}: $e")
        null
    }

    fun write(file: File, text: String) {
        val af = AtomicFile(file)
        val out = af.startWrite()
        try {
            out.write(text.toByteArray(Charsets.UTF_8))
            af.finishWrite(out)
        } catch (e: Exception) {
            af.failWrite(out)
            Log.w("airhand", "can't write ${file.name}: $e")
        }
    }
}

/** 默认手势方式。虚拟鼠标只在当前会话中打开。 */
enum class TouchMode(val id: String) {
    AUTO("auto"), TRACKPAD("trackpad"), TOUCH("touch");

    companion object {
        fun of(id: String?) = entries.firstOrNull { it.id == id } ?: AUTO
    }
}

/** 电视上画面怎样放进屏幕：完整显示（比例不同时有黑边）/ 铺满（保持比例，裁掉超出的部分）/ 拉伸（填满，不保持比例） */
enum class ScaleMode(val id: String) {
    FIT("fit"), FILL("fill"), STRETCH("stretch");

    companion object {
        fun of(id: String?) = entries.firstOrNull { it.id == id } ?: FIT
    }
}

/** 外接鼠标滚轮怎么换算：自适应（慢滚一格只走一半、连着快滚加速到两倍，贴近 macOS 的手感）/ 固定（每格一样远） */
enum class WheelMode(val id: String) {
    ADAPTIVE("adaptive"), LINEAR("linear");

    companion object {
        fun of(id: String?) = entries.firstOrNull { it.id == id } ?: ADAPTIVE
    }
}

/** 远控悬浮菜单展开风格：底部抽屉（默认）/ 可上下滚动的悬浮面板 */
enum class SessionMenuStyle(val id: String) {
    SHEET("sheet"), FLOATING("floating");

    companion object {
        fun of(id: String?) = entries.firstOrNull { it.id == id } ?: SHEET
    }
}

/** 界面外观主题模式：跟随系统（默认）/ 浅色 / 深色 */
enum class ThemeMode(val id: String) {
    AUTO("auto"), LIGHT("light"), DARK("dark");

    companion object {
        fun of(id: String?) = entries.firstOrNull { it.id == id } ?: AUTO
    }
}

/** Windows 锁屏登录选项：自动识别（默认）/ 指定 PIN / 指定登录密码 */
enum class UnlockMethod(val wire: String) {
    AUTO("auto"), PIN("pin"), PASSWORD("password");

    companion object {
        fun of(wire: String?) = entries.firstOrNull { it.wire == wire } ?: AUTO
    }
}

data class Settings(
    /** 中转服务器 host:port */
    val server: String = BuildConfig.DEFAULT_SERVER,
    /** 服务器证书指纹，空字符串表示第一次连上时记下服务器的证书（[trustedFp]），之后只认它 */
    val fingerprint: String = BuildConfig.DEFAULT_SERVER_FP,
    /** 没有填指纹时，第一次连上服务器时记下的指纹（Rust 的 serverTrust 事件），和记下它时的服务器地址 */
    val trustedServer: String = "",
    val trustedFp: String = "",
    /** 告诉对方的本机名称，空字符串表示用系统里的设备名称 */
    val deviceName: String = "",
    /** 默认画质预设 */
    val preset: String = "balanced",
    val touchMode: TouchMode = TouchMode.AUTO,
    /** 连接后播放对方的声音 */
    val audio: Boolean = true,
    /** 看视频时让画面与声音对齐，关闭时优先操作延迟。 */
    val avSync: Boolean = false,
    /** 视频编码格式：空字符串表示自动（双方都支持的压缩率最高的格式），否则是 `Codec.wire` */
    val codec: String = "",
    /** 电视上画面的缩放方式 */
    val tvScale: ScaleMode = ScaleMode.FIT,
    /** 控制手机时显示返回 / 主页 / 最近任务按钮 */
    val navKeys: Boolean = true,
    /** 远程画面上方显示状态信息（走的路、编码格式、帧率、分辨率、码率、解码器、解码耗时、延迟、抖动、卡顿帧） */
    val showStats: Boolean = false,
    /** 设备列表是否为同账号在线设备静默预载加密预览画面（可选设置，不唤醒休眠屏幕） */
    val devicePreview: Boolean = true,
    /** 手机上的远程画面跟着手机的方向（重力感应）横 / 竖；关掉时跟着对方的画面走。菜单里都可以手动换 */
    val autoRotate: Boolean = true,
    /**
     * 对方把光标画进了画面里时（拖动、缩放窗口等）也画本机的光标：跟手，只是和画面里的那个一起有两个。
     * 关掉时只看画面里的（见 [app.airhand.android.ui.session.RemoteView]）
     */
    val localCursor: Boolean = false,
    /** 外接鼠标的滚轮反过来滚（屏幕上的双指滑动不变） */
    val reverseWheel: Boolean = false,
    /** 外接鼠标滚轮的速度：百分比，[WHEEL_SPEED_MIN]..[WHEEL_SPEED_MAX] */
    val wheelSpeed: Int = 100,
    /** 外接鼠标滚轮怎么换算 */
    val wheelMode: WheelMode = WheelMode.ADAPTIVE,
    /** 外接鼠标平滑滚动：每一格拆成几小步、约 16 ms 一步发出去（加起来不变），控制 Mac 时更像触控板 */
    val smoothWheel: Boolean = false,
    /**
     * 屏幕上双指滑动的速度：百分比，100 是每 dp 1.5（见 Gestures.WHEEL_PER_DP），[TOUCH_SCROLL_MIN] 起，
     * 最多到按 dp 换算之前的速度（每像素 3），能设到多少要看屏幕密度（Gestures.maxScrollPercent）
     */
    val touchScrollSpeed: Int = 100,
    /** 屏幕上双指滑动松手后接着滚一会儿（惯性） */
    val touchScrollFling: Boolean = false,
    /** 已经看过的手势说明（trackpad / touch / tv） */
    val tipsSeen: Set<String> = emptySet(),
    /**
     * 本机的端到端加密身份：64 位十六进制的私钥（X25519，见 Rust 的 `airhand_link::secure::Identity`）。
     * 做被控端和做控制端用同一个；配对过的电脑靠它认出本机。空字符串表示还没有（见 [SettingsStore.identity]）
     */
    val identity: String = "",
    /** 更新通道：正式版（默认）/ 预发布版（见 core/Update.kt） */
    val updateChannel: UpdateChannel = UpdateChannel.STABLE,
    /** 打开 Airhand 时自动检查更新（最多 6 小时一次） */
    val checkUpdates: Boolean = true,
    /** 外接物理键盘按下 Esc / 返回键时拦截发给远端 Esc，避免误触发返回退出（触屏手势返回不受影响） */
    val capturePhysicalEsc: Boolean = true,
    /** 外接物理键盘的底层按键映射规则（scanCode 优先、keyCode 回退） */
    val keyRemaps: List<KeyRemapRule> = emptyList(),
    /** 连接到支持的电脑（Windows / Mac）时自动打开防窥模式 */
    val autoPrivacy: Boolean = false,
    /** 触控板模式启用 macOS 三指拖移（关闭后改为三指滑动手势） */
    val threeFingerDrag: Boolean = true,
    /** 触控板模式双指捏合发送远端 Ctrl+滚轮缩放（关闭时缩放本地画面） */
    val pinchRemoteZoom: Boolean = false,
    /** 触控板模式双指左右轻扫触发前进/后退（类 macOS，关闭时改为水平滚动） */
    val twoFingerSwipeNav: Boolean = true,
    /** 同时长按屏幕左右两侧边缘开关固定会话（Android 屏幕固定） */
    val dualEdgePin: Boolean = false,
    /** 触控板指针灵敏度倍率：百分比，50..200 */
    val trackpadSensitivity: Int = 100,
    /** 启用 10-bit HDR10 串流（被控端 Windows 开启 HDR 且本机屏幕支持时生效） */
    val hdr: Boolean = false,
    /** 连接 Windows 时请求主机自适应分辨率以匹配控制端全屏比例（断开自动恢复） */
    val adaptiveResolution: Boolean = false,
    /** 手机/平板画面缩放方式（完整显示 / 铺满全屏 / 拉伸） */
    val phoneScale: ScaleMode = ScaleMode.FIT,
    /** 外接鼠标与 POGO/蓝牙触控板用于控制远端电脑；关闭时完全留给平板本机系统使用 */
    val externalPointerToRemote: Boolean = true,
    /** 外接物理键盘用于控制远端电脑；关闭时完全留给平板本机输入法与快捷键使用 */
    val externalKeyboardToRemote: Boolean = true,
    /** 拍照/相册直传电脑时发送原图（关闭时默认长边压缩至 2048px JPEG） */
    val dropOriginalQuality: Boolean = false,
    /** 拍照/相册直传电脑写入剪贴板后自动触发粘贴（Ctrl+V / Cmd+V） */
    val dropAutoPaste: Boolean = false,
    /** Android 远控悬浮菜单里是否显示文件传输入口（独立开关，与桌面浮窗互不影响） */
    val transferFloatMenu: Boolean = true,
    /** 是否在 Android 通知栏 / 任务栏固定快捷传文件入口 */
    val transferNotificationPinned: Boolean = false,
    /** 是否开启未远控时的后台仅传文件轻连接通道（自动连接已配对电脑，不抓屏、不亮屏、断开不锁屏） */
    val quickTransferBackground: Boolean = false,
    /** 未远控快捷传文件默认目标设备控制码（空字符串表示自动选择最近连过的桌面电脑） */
    val quickTransferTargetCode: String = "",
    /** 复制文件/图片自动快传：关闭时电脑端 Ctrl+C 复制文件/图片源头拦截，仅电脑悬浮窗拖拽会下载到本地 */
    val enableClipboardFileSync: Boolean = false,
    /** 文字/链接发送：关闭时隐藏入口并拦截文字/链接发送事件 */
    val enableTextLinkSend: Boolean = false,
    /** 剪贴板文本同步：关闭时停止双端剪贴板文本推送与同步，并隐藏发剪贴板入口 */
    val enableClipboardSync: Boolean = false,
    /** 可选 ScanDrop 服务地址（支持二维码分享与扫码导入；私有版可默认预置） */
    val scandropUrl: String = BuildConfig.DEFAULT_SCANDROP_URL,
    /** 开启声音时静音被控端本机扬声器，仅在控制端播放 */
    val muteHostAudio: Boolean = true,
    /** 专业模式：默认关闭以保持首页简洁，开启后显示局域网直连、SSH 终端等极客入口 */
    val advancedMode: Boolean = false,
    /** 是否已看过首次远程会话手势引导提示 */
    val gestureGuideSeen: Boolean = false,
    /** 点击远端输入框时自动显示键盘，外接键盘控制远端时避让。 */
    val autoShowKeyboard: Boolean = true,
    /** 单独保存类型，关闭再开启自动弹出时仍记住选择。旧配置沿用系统输入法。 */
    val autoUseVirtualKeyboard: Boolean = false,
    /** 会话内右侧/左侧浮动菜单圆钮静止后自动贴边收起为半透明小条，避免遮挡画面和误触 */
    val floatingHandleAutoHide: Boolean = true,
    /** 远控悬浮球/悬浮条不透明度（百分比 25..100，默认 85） */
    val floatingHandleOpacity: Int = 85,
    /** 远控菜单展开风格：底部抽屉（SHEET）或可上下滚动的磨砂悬浮面板（FLOATING） */
    val sessionMenuStyle: SessionMenuStyle = SessionMenuStyle.SHEET,
    /** 远控时切回桌面自动进入小窗（PiP）模式（手机与平板均支持） */
    val tabletAutoPip: Boolean = true,
    /** 平板远控时隐藏顶部悬浮栏，避免遮挡画面 */
    val tabletTopBarHidden: Boolean = false,
    /** 远控切回桌面自动变小窗时强制保持横屏 16:9 比例 */
    val pipForceLandscape: Boolean = true,
    /** 界面外观主题：跟随系统（AUTO）/ 浅色（LIGHT）/ 深色（DARK） */
    val themeMode: ThemeMode = ThemeMode.AUTO,
    /** WebDAV 云同步配置（本地保存，密码绝不上传） */
    val webdavUrl: String = "",
    val webdavUser: String = "",
    val webdavPassword: String = "",
    val webdavRemoteFile: String = WebDavSync.DEFAULT_REMOTE_FILE,
    val webdavProfileId: String = "",
    val webdavAutoSync: Boolean = BuildConfig.AUTH_URL.isNotBlank(),
    /** 自动同步周期（分钟）：0 = 仅启动/变更触发，>0 = 按周期定时同步 */
    val webdavAutoSyncIntervalMin: Int = WebDavSync.DEFAULT_AUTO_SYNC_INTERVAL_MIN,
    /** 留存备份总份数（含最新主文件，范围 1..50；私有账号版固定为 1） */
    val webdavBackupRetention: Int = if (BuildConfig.AUTH_URL.isNotBlank()) 1 else WebDavSync.DEFAULT_BACKUP_RETENTION,
    val webdavSyncDevices: Boolean = true,
    val webdavSyncServer: Boolean = !BuildConfig.LOCK_SERVERS && BuildConfig.AUTH_URL.isBlank(),
    val webdavSyncSettings: Boolean = true,
    val webdavSourceProfile: String = WebDavSync.SOURCE_ALL,
    val webdavLastSyncAt: Long = 0L,
    val pendingSettings: Set<String> = emptySet(),
    val settingsRevision: Long = 0L,
    /** 账号云同步缓存的其他设备直连地址（含 Tailscale 100.x IP:port，供无 Root Android 扫描发现） */
    val cachedPeerDirectAddrs: List<String> = emptyList(),
    /** 账号云同步缓存的桌面端 Tailscale 在线节点清单（JSON 字符串），供无 Root Android 完整扫描 Tailscale SSH 主机 */
    val cachedTailscalePeersJson: String = "",
) {
    /** 为现在的服务器记下的指纹（换了服务器就不算） */
    val learnedFp: String? get() = trustedFp.takeIf { it.isNotBlank() && trustedServer.trim() == server.trim() }

    /** 传给 Rust 的 `trust`（`airhand_android::ctl::LinkSettings`） */
    fun trustJson(): Any =
        if (trustedFp.isBlank()) JSONObject.NULL else JSONObject().put("server", trustedServer).put("fp", trustedFp)

    fun toJson(): JSONObject = JSONObject()
        .put("server", server)
        .put("fingerprint", fingerprint)
        .put("trustedServer", trustedServer)
        .put("trustedFp", trustedFp)
        .put("deviceName", deviceName)
        .put("preset", preset)
        .put("touchMode", touchMode.id)
        .put("audio", audio)
        .put("avSync", avSync)
        .put("codec", codec)
        .put("tvScale", tvScale.id)
        .put("navKeys", navKeys)
        .put("showStats", showStats)
        .put("devicePreview", devicePreview)
        .put("autoRotate", autoRotate)
        .put("localCursorDuringDrag", localCursor)
        .put("reverseWheel", reverseWheel)
        .put("wheelSpeed", wheelSpeed)
        .put("wheelMode", wheelMode.id)
        .put("smoothWheel", smoothWheel)
        .put("touchScrollSpeed", touchScrollSpeed)
        .put("touchScrollFling", touchScrollFling)
        .put("tipsSeen", JSONArray(tipsSeen.toList()))
        .put("identity", identity)
        .put("updateChannel", updateChannel.id)
        .put("checkUpdates", checkUpdates)
        .put("capturePhysicalEsc", capturePhysicalEsc)
        .put("keyRemaps", JSONArray(keyRemaps.map { it.toJson() }))
        .put("autoPrivacy", autoPrivacy)
        .put("threeFingerDrag", threeFingerDrag)
        .put("pinchRemoteZoom", pinchRemoteZoom)
        .put("twoFingerSwipeNav", twoFingerSwipeNav)
        .put("dualEdgePin", dualEdgePin)
        .put("trackpadSensitivity", trackpadSensitivity)
        .put("hdr", hdr)
        .put("adaptiveResolution", adaptiveResolution)
        .put("phoneScale", phoneScale.id)
        .put("externalPointerToRemote", externalPointerToRemote)
        .put("externalKeyboardToRemote", externalKeyboardToRemote)
        .put("dropOriginalQuality", dropOriginalQuality)
        .put("dropAutoPaste", dropAutoPaste)
        .put("transferFloatMenu", transferFloatMenu)
        .put("transferNotificationPinned", transferNotificationPinned)
        .put("quickTransferBackground", quickTransferBackground)
        .put("quickTransferTargetCode", quickTransferTargetCode)
        .put("enableClipboardFileSync", enableClipboardFileSync)
        .put("enableTextLinkSend", enableTextLinkSend)
        .put("enableClipboardSync", enableClipboardSync)
        .put("scandropUrl", scandropUrl)
        .put("muteHostAudio", muteHostAudio)
        .put("advancedMode", advancedMode)
        .put("gestureGuideSeen", gestureGuideSeen)
        .put("autoShowKeyboard", autoShowKeyboard)
        .put("autoUseVirtualKeyboard", autoUseVirtualKeyboard)
        .put("floatingHandleAutoHide", floatingHandleAutoHide)
        .put("floatingHandleOpacity", floatingHandleOpacity)
        .put("sessionMenuStyle", sessionMenuStyle.id)
        .put("tabletAutoPip", tabletAutoPip)
        .put("tabletTopBarHidden", tabletTopBarHidden)
        .put("pipForceLandscape", pipForceLandscape)
        .put("themeMode", themeMode.id)
        .put("webdavUrl", webdavUrl)
        .put("webdavUser", webdavUser)
        .put("webdavPassword", webdavPassword)
        .put("webdavRemoteFile", webdavRemoteFile)
        .put("webdavProfileId", webdavProfileId)
        .put("webdavAutoSync", webdavAutoSync)
        .put("webdavAutoSyncIntervalMin", webdavAutoSyncIntervalMin)
        .put("webdavBackupRetention", webdavBackupRetention)
        .put("webdavSyncDevices", webdavSyncDevices)
        .put("webdavSyncServer", webdavSyncServer)
        .put("webdavSyncSettings", webdavSyncSettings)
        .put("webdavSourceProfile", webdavSourceProfile)
        .put("webdavLastSyncAt", webdavLastSyncAt)
        .put("pendingSettings", JSONArray(pendingSettings.toList()))
        .put("settingsRevision", settingsRevision)
        .put("cachedPeerDirectAddrs", JSONArray(cachedPeerDirectAddrs))
        .put("cachedTailscalePeersJson", cachedTailscalePeersJson)

    companion object {
        const val WHEEL_SPEED_MIN = 5
        const val WHEEL_SPEED_MAX = 200
        const val WHEEL_SPEED_STEP = 5
        const val TOUCH_SCROLL_MIN = 5
        const val TOUCH_SCROLL_STEP = 5
        const val TRACKPAD_SENS_MIN = 50
        const val TRACKPAD_SENS_MAX = 200
        const val TRACKPAD_SENS_STEP = 10
        const val FLOAT_OPACITY_MIN = 25
        const val FLOAT_OPACITY_MAX = 100
        const val FLOAT_OPACITY_STEP = 5

        /** 存着的双指滑动速度认到多少（屏幕密度 5 的上限）；这台能设到多少见 Gestures.maxScrollPercent */
        const val TOUCH_SCROLL_MAX = 1000

        fun parse(o: JSONObject): Settings {
            val d = Settings()
            val tips = o.optJSONArray("tipsSeen")
            val remapsArr = o.optJSONArray("keyRemaps")
            val remaps = if (remapsArr == null) {
                emptyList()
            } else {
                (0 until remapsArr.length()).mapNotNull { i ->
                    remapsArr.optJSONObject(i)?.let { KeyRemapRule.parse(it) }
                }
            }
            return Settings(
                server = if (BuildConfig.LOCK_SERVERS) d.server else o.optString("server", d.server).ifBlank { d.server },
                fingerprint = if (BuildConfig.LOCK_SERVERS) d.fingerprint else o.optString("fingerprint", d.fingerprint),
                trustedServer = o.optString("trustedServer", ""),
                trustedFp = o.optString("trustedFp", ""),
                deviceName = o.optString("deviceName", ""),
                preset = o.optString("preset", d.preset),
                touchMode = TouchMode.of(o.optStringOrNull("touchMode")),
                audio = o.optBoolean("audio", d.audio),
                avSync = o.optBoolean("avSync", d.avSync),
                codec = o.optString("codec", d.codec),
                tvScale = ScaleMode.of(o.optStringOrNull("tvScale")),
                navKeys = o.optBoolean("navKeys", d.navKeys),
                showStats = o.optBoolean("showStats", d.showStats),
                devicePreview = o.optBoolean("devicePreview", d.devicePreview),
                autoRotate = o.optBoolean("autoRotate", d.autoRotate),
                // 旧版默认叠画两个光标，也会把默认值写入配置。升级后从单光标开始。
                localCursor = o.optBoolean("localCursorDuringDrag", d.localCursor),
                reverseWheel = o.optBoolean("reverseWheel", d.reverseWheel),
                wheelSpeed = o.optInt("wheelSpeed", d.wheelSpeed).takeIf { it in WHEEL_SPEED_MIN..WHEEL_SPEED_MAX } ?: d.wheelSpeed,
                wheelMode = WheelMode.of(o.optStringOrNull("wheelMode")),
                smoothWheel = o.optBoolean("smoothWheel", d.smoothWheel),
                touchScrollSpeed = o.optInt("touchScrollSpeed", d.touchScrollSpeed).takeIf { it in TOUCH_SCROLL_MIN..TOUCH_SCROLL_MAX } ?: d.touchScrollSpeed,
                touchScrollFling = o.optBoolean("touchScrollFling", d.touchScrollFling),
                tipsSeen = if (tips == null) emptySet() else (0 until tips.length()).map { tips.getString(it) }.toSet(),
                identity = o.optString("identity", ""),
                updateChannel = UpdateChannel.of(o.optStringOrNull("updateChannel")),
                checkUpdates = o.optBoolean("checkUpdates", d.checkUpdates),
                capturePhysicalEsc = o.optBoolean("capturePhysicalEsc", d.capturePhysicalEsc),
                keyRemaps = remaps,
                autoPrivacy = o.optBoolean("autoPrivacy", d.autoPrivacy),
                threeFingerDrag = o.optBoolean("threeFingerDrag", d.threeFingerDrag),
                pinchRemoteZoom = o.optBoolean("pinchRemoteZoom", d.pinchRemoteZoom),
                twoFingerSwipeNav = o.optBoolean("twoFingerSwipeNav", d.twoFingerSwipeNav),
                dualEdgePin = o.optBoolean("dualEdgePin", d.dualEdgePin),
                trackpadSensitivity = o.optInt("trackpadSensitivity", d.trackpadSensitivity)
                    .takeIf { it in TRACKPAD_SENS_MIN..TRACKPAD_SENS_MAX } ?: d.trackpadSensitivity,
                hdr = o.optBoolean("hdr", d.hdr),
                adaptiveResolution = o.optBoolean("adaptiveResolution", d.adaptiveResolution),
                phoneScale = ScaleMode.of(o.optStringOrNull("phoneScale")),
                externalPointerToRemote = o.optBoolean("externalPointerToRemote", d.externalPointerToRemote),
                externalKeyboardToRemote = o.optBoolean("externalKeyboardToRemote", d.externalKeyboardToRemote),
                dropOriginalQuality = o.optBoolean("dropOriginalQuality", d.dropOriginalQuality),
                dropAutoPaste = o.optBoolean("dropAutoPaste", d.dropAutoPaste),
                transferFloatMenu = o.optBoolean("transferFloatMenu", d.transferFloatMenu),
                transferNotificationPinned = o.optBoolean("transferNotificationPinned", d.transferNotificationPinned),
                quickTransferBackground = o.optBoolean("quickTransferBackground", d.quickTransferBackground),
                quickTransferTargetCode = o.optString("quickTransferTargetCode", d.quickTransferTargetCode),
                enableClipboardFileSync = o.optBoolean("enableClipboardFileSync", d.enableClipboardFileSync),
                enableTextLinkSend = o.optBoolean("enableTextLinkSend", d.enableTextLinkSend),
                enableClipboardSync = o.optBoolean("enableClipboardSync", d.enableClipboardSync),
                scandropUrl = if (BuildConfig.LOCK_SERVERS) d.scandropUrl else o.optString("scandropUrl", d.scandropUrl).ifBlank { d.scandropUrl },
                muteHostAudio = o.optBoolean("muteHostAudio", d.muteHostAudio),
                advancedMode = o.optBoolean("advancedMode", d.advancedMode),
                gestureGuideSeen = o.optBoolean("gestureGuideSeen", d.gestureGuideSeen),
                autoShowKeyboard = o.optBoolean("autoShowKeyboard", d.autoShowKeyboard),
                autoUseVirtualKeyboard = o.optBoolean("autoUseVirtualKeyboard", d.autoUseVirtualKeyboard),
                floatingHandleAutoHide = o.optBoolean("floatingHandleAutoHide", d.floatingHandleAutoHide),
                floatingHandleOpacity = o.optInt("floatingHandleOpacity", d.floatingHandleOpacity)
                    .coerceIn(FLOAT_OPACITY_MIN, FLOAT_OPACITY_MAX),
                sessionMenuStyle = SessionMenuStyle.of(o.optStringOrNull("sessionMenuStyle")),
                tabletAutoPip = o.optBoolean("tabletAutoPip", d.tabletAutoPip),
                tabletTopBarHidden = o.optBoolean("tabletTopBarHidden", d.tabletTopBarHidden),
                pipForceLandscape = o.optBoolean("pipForceLandscape", d.pipForceLandscape),
                themeMode = ThemeMode.of(o.optStringOrNull("themeMode")),
                webdavUrl = o.optString("webdavUrl", d.webdavUrl),
                webdavUser = o.optString("webdavUser", d.webdavUser),
                webdavPassword = o.optString("webdavPassword", d.webdavPassword),
                webdavRemoteFile = if (BuildConfig.AUTH_URL.isNotBlank()) WebDavSync.DEFAULT_REMOTE_FILE else o.optString("webdavRemoteFile", d.webdavRemoteFile).ifBlank { d.webdavRemoteFile },
                webdavProfileId = o.optString("webdavProfileId", d.webdavProfileId),
                webdavAutoSync = o.optBoolean("webdavAutoSync", d.webdavAutoSync),
                webdavAutoSyncIntervalMin = o.optInt("webdavAutoSyncIntervalMin", d.webdavAutoSyncIntervalMin).coerceAtLeast(0),
                webdavBackupRetention = if (BuildConfig.AUTH_URL.isNotBlank()) 1 else o.optInt("webdavBackupRetention", d.webdavBackupRetention)
                    .coerceIn(WebDavSync.MIN_BACKUP_RETENTION, WebDavSync.MAX_BACKUP_RETENTION),
                webdavSyncDevices = o.optBoolean("webdavSyncDevices", d.webdavSyncDevices),
                webdavSyncServer = if (BuildConfig.LOCK_SERVERS || BuildConfig.AUTH_URL.isNotBlank()) false else o.optBoolean("webdavSyncServer", d.webdavSyncServer),
                webdavSyncSettings = o.optBoolean("webdavSyncSettings", d.webdavSyncSettings),
                webdavSourceProfile = if (BuildConfig.AUTH_URL.isNotBlank()) WebDavSync.SOURCE_ALL else o.optString("webdavSourceProfile", d.webdavSourceProfile).ifBlank { d.webdavSourceProfile },
                webdavLastSyncAt = o.optLong("webdavLastSyncAt", 0L),
                settingsRevision = o.optLong("settingsRevision", 0L),
                pendingSettings = o.optJSONArray("pendingSettings")?.let { arr ->
                    (0 until arr.length()).mapNotNull { i -> arr.optString(i, "").takeIf { it.isNotBlank() } }.toSet()
                } ?: emptySet(),
                cachedPeerDirectAddrs = o.optJSONArray("cachedPeerDirectAddrs")?.takeIf { o.optBoolean("webdavSyncDevices", true) }?.let { arr ->
                    (0 until arr.length()).mapNotNull { i -> arr.optString(i, "").trim().takeIf { it.isNotEmpty() } }
                } ?: emptyList(),
                cachedTailscalePeersJson = if (o.optBoolean("webdavSyncDevices", true)) o.optString("cachedTailscalePeersJson", "") else "",
            )
        }
    }
}

class SettingsStore(
    private val context: Context,
    private val accountScoped: Boolean = false,
    initialUserId: String? = null,
) {
    private val legacyFile = File(context.filesDir, "settings.json")
    @Volatile private var accountId = initialUserId
    private var file = scopedAccountFile(context, "settings.json", accountScoped, accountId)
    private val _flow = MutableStateFlow(load(file))
    val flow: StateFlow<Settings> = _flow.asStateFlow()
    val value: Settings get() = _flow.value

    private val systemName: String = defaultDeviceName(context)

    init {
        if (accountScoped && accountId != null) {
            migrateLegacyAccountFileOnce(context, legacyFile, file, "settings-account-migration-v1")
            _flow.value = load(file)
        }
    }

    private fun load(target: File): Settings =
        JsonFile.read(target)?.let { runCatching { Settings.parse(JSONObject(it)) }.getOrNull() } ?: Settings()

    @Synchronized
    fun switchAccount(userId: String?) {
        if (!accountScoped || userId == accountId) return
        val nextFile = scopedAccountFile(context, "settings.json", true, userId)
        if (userId != null) {
            migrateLegacyAccountFileOnce(context, legacyFile, nextFile, "settings-account-migration-v1")
        }
        accountId = userId
        file = nextFile
        _flow.value = load(nextFile)
    }

    @Synchronized
    fun update(f: (Settings) -> Settings) {
        var next = f(_flow.value)
        if (!next.webdavSyncDevices) {
            next = next.copy(cachedPeerDirectAddrs = emptyList(), cachedTailscalePeersJson = "")
        }
        if (BuildConfig.LOCK_SERVERS) {
            next = next.copy(
                server = BuildConfig.DEFAULT_SERVER,
                fingerprint = BuildConfig.DEFAULT_SERVER_FP,
                scandropUrl = BuildConfig.DEFAULT_SCANDROP_URL,
            )
        }
        if (next == _flow.value) return
        _flow.value = next
        JsonFile.write(file, next.toJson().toString())
    }

    /** 第一次连上服务器时记下的证书指纹（Rust 的 serverTrust 事件）。设置里填了指纹时用不到，也照样记着 */
    fun learnTrust(server: String, fp: String) {
        if (server.isBlank() || fp.isBlank()) return
        update { it.copy(trustedServer = server, trustedFp = fp) }
    }

    /** 告诉对方的本机名称 */
    fun deviceName(): String = value.deviceName.trim().ifEmpty { systemName }

    /** 本机的端到端加密身份（传给 Rust 的 `identity`）。还没有就生成一个并保存：X25519 的私钥就是 32 个随机字节 */
    @Synchronized
    fun identity(): String {
        value.identity.takeIf { it.length == 64 }?.let { return it }
        val bytes = ByteArray(32).also { java.security.SecureRandom().nextBytes(it) }
        val hex = bytes.joinToString("") { "%02x".format(it) }
        update { it.copy(identity = hex) }
        return hex
    }

    /** Rust 生成了身份（没有传给它时的 identity 事件）：还没有的话记下来 */
    @Synchronized
    fun learnIdentity(key: String) {
        if (value.identity.length != 64 && key.length == 64) update { it.copy(identity = key) }
    }

    companion object {
        fun defaultDeviceName(context: Context): String {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N_MR1) {
                runCatching {
                    SystemSettings.Global.getString(context.contentResolver, SystemSettings.Global.DEVICE_NAME)
                }.getOrNull()?.takeIf { it.isNotBlank() }?.let { return it }
            }
            val model = Build.MODEL ?: ""
            val maker = Build.MANUFACTURER ?: ""
            return if (model.startsWith(maker, ignoreCase = true)) model
            else "${maker.replaceFirstChar { it.uppercase() }} $model".trim()
        }
    }
}

/** 连接过的设备 */
data class SavedDevice(
    /** 6 位控制码 */
    val code: String,
    /** 用户起的名字，null 表示用对方的设备名 */
    val alias: String? = null,
    val hostName: String = "",
    val hostOs: String = "",
    /** 重连凭证（32 位十六进制）：对方不在线时可以等它上线，不算猜码 */
    val resume: String? = null,
    val lastUsed: Long = 0,
    /** 对方的端到端加密公钥（64 位十六进制，第一次连上时记下）：之后只认它 */
    val hostKey: String? = null,
    /** 控制这台 Mac 时互换外接键盘的 Ctrl 和 ⌘（会话菜单的快捷键页里开关，和桌面控制台一样按设备记住） */
    val swapCtrlCommand: Boolean = false,
    /** 连接这台 Windows 电脑且检测到锁屏时自动注入已保存的 PIN / 登录密码（由用户自行开启） */
    val autoUnlock: Boolean = false,
    /** 注入 PIN / 登录密码后若仍未解锁则自动按一次 Enter 提交（Windows Hello 数字 PIN 自动提交时会自动跳过） */
    val unlockAutoSubmit: Boolean = true,
    /** Windows 锁屏登录选项：自动识别（默认）/ 指定 PIN / 指定登录密码 */
    val unlockMethod: UnlockMethod = UnlockMethod.AUTO,
    /** 设备分组名称（null 表示未分组，随账号同步） */
    val group: String? = null,
) {
    fun title(): String = alias?.takeIf { it.isNotBlank() } ?: hostName.takeIf { it.isNotBlank() } ?: ""

    fun toJson(): JSONObject = JSONObject()
        .put("code", code)
        .put("alias", alias ?: JSONObject.NULL)
        .put("hostName", hostName)
        .put("hostOs", hostOs)
        .put("resume", resume ?: JSONObject.NULL)
        .put("lastUsed", lastUsed)
        .put("hostKey", hostKey ?: JSONObject.NULL)
        .put("swapCtrlCommand", swapCtrlCommand)
        .put("autoUnlock", autoUnlock)
        .put("unlockAutoSubmit", unlockAutoSubmit)
        .put("unlockMethod", unlockMethod.wire)
        .put("group", group ?: JSONObject.NULL)

    companion object {
        fun parse(o: JSONObject) = SavedDevice(
            code = o.getString("code"),
            alias = o.optStringOrNull("alias"),
            hostName = o.optString("hostName"),
            hostOs = o.optString("hostOs"),
            resume = o.optStringOrNull("resume"),
            lastUsed = o.optLong("lastUsed"),
            hostKey = o.optStringOrNull("hostKey"),
            swapCtrlCommand = o.optBoolean("swapCtrlCommand"),
            autoUnlock = o.optBoolean("autoUnlock", false),
            unlockAutoSubmit = o.optBoolean("unlockAutoSubmit", true),
            unlockMethod = UnlockMethod.of(o.optStringOrNull("unlockMethod")),
            group = o.optStringOrNull("group")?.trim()?.ifEmpty { null },
        )
    }
}

class DeviceStore(
    context: Context,
    private val accountScoped: Boolean = false,
    initialUserId: String? = null,
    private val onRemoved: (String) -> Unit = {},
    private val onCleared: () -> Unit = {},
    private val onChanged: () -> Unit = {},
) {
    private val filesContext = context
    private val legacyFile = File(context.filesDir, "devices.json")
    private val legacyDeletedFile = File(context.filesDir, "deleted_devices.json")
    @Volatile private var accountId = initialUserId
    private var file = scopedAccountFile(context, "devices.json", accountScoped, accountId)
    private var deletedFile = scopedAccountFile(context, "deleted_devices.json", accountScoped, accountId)
    private val _flow = MutableStateFlow(load(file))
    val flow: StateFlow<List<SavedDevice>> = _flow.asStateFlow()
    private var deleted = loadDeleted(deletedFile)

    init {
        if (accountScoped && accountId != null) {
            migrateLegacyAccountFileOnce(filesContext, legacyFile, file, "devices-account-migration-v1")
            val marker = File(filesContext.filesDir, "deleted-devices-account-migration-v1")
            if (!marker.exists()) {
                if (!deletedFile.exists()) JsonFile.read(legacyDeletedFile)?.let { JsonFile.write(deletedFile, it) }
                JsonFile.write(marker, "done")
            }
            deleted = loadDeleted(deletedFile)
            _flow.value = load(file)
        }
    }

    private fun loadDeleted(target: File): MutableMap<String, Long> {
        val text = JsonFile.read(target) ?: return HashMap()
        return runCatching {
            val o = JSONObject(text)
            val m = HashMap<String, Long>()
            val ks = o.keys()
            while (ks.hasNext()) {
                val k = ks.next()
                m[k] = o.optLong(k, 0L)
            }
            m
        }.getOrDefault(HashMap())
    }

    private fun saveDeleted() {
        val o = JSONObject()
        deleted.entries.sortedByDescending { it.value }.take(200).forEach { (k, v) -> o.put(k, v) }
        JsonFile.write(deletedFile, o.toString())
    }

    @Synchronized
    fun deletedMap(): Map<String, Long> = HashMap(deleted)

    private fun isSixDigitCode(c: String): Boolean =
        c.length == 6 && c.all { it.isDigit() } && !c.startsWith('0')

    private fun isSameDevice(a: SavedDevice, code: String, hostKey: String?): Boolean {
        if (a.code == code) return true
        val ak = a.hostKey?.trim()?.lowercase().orEmpty()
        val bk = hostKey?.trim()?.lowercase().orEmpty()
        return ak.isNotEmpty() && ak == bk
    }

    private fun mergeDevices(newest: SavedDevice, older: SavedDevice): SavedDevice {
        val keepCode = when {
            isSixDigitCode(newest.code) -> newest.code
            isSixDigitCode(older.code) -> older.code
            else -> newest.code
        }
        val keepResume = when {
            isSixDigitCode(newest.code) -> newest.resume?.takeIf { it.isNotBlank() } ?: older.resume
            isSixDigitCode(older.code) -> older.resume?.takeIf { it.isNotBlank() } ?: newest.resume
            else -> newest.resume?.takeIf { it.isNotBlank() } ?: older.resume
        }
        return newest.copy(
            code = keepCode,
            alias = newest.alias?.takeIf { it.isNotBlank() } ?: older.alias,
            hostName = newest.hostName.ifBlank { older.hostName },
            hostOs = newest.hostOs.ifBlank { older.hostOs },
            resume = keepResume,
            lastUsed = maxOf(newest.lastUsed, older.lastUsed),
            hostKey = newest.hostKey?.takeIf { it.isNotBlank() } ?: older.hostKey,
            swapCtrlCommand = newest.swapCtrlCommand || older.swapCtrlCommand,
            autoUnlock = newest.autoUnlock || older.autoUnlock,
            unlockAutoSubmit = newest.unlockAutoSubmit,
            unlockMethod = if (newest.autoUnlock) newest.unlockMethod else older.unlockMethod,
            group = newest.group?.takeIf { it.isNotBlank() } ?: older.group,
        )
    }

    /** 按 code 与端到端公钥 hostKey 自动合并配对中转、局域网、Tailscale 指向同一台设备的重复条目 */
    private fun dedup(list: List<SavedDevice>): List<SavedDevice> {
        val sorted = list.sortedByDescending { it.lastUsed }
        val out = ArrayList<SavedDevice>(sorted.size)
        for (item in sorted) {
            val idx = out.indexOfFirst { isSameDevice(it, item.code, item.hostKey) }
            if (idx < 0) {
                out.add(item)
            } else {
                out[idx] = mergeDevices(out[idx], item)
            }
        }
        return out.sortedByDescending { it.lastUsed }.take(MAX)
    }

    private fun load(target: File): List<SavedDevice> {
        val text = JsonFile.read(target) ?: return emptyList()
        return dedup(
            runCatching {
                val a = JSONArray(text)
                (0 until a.length()).mapNotNull { runCatching { SavedDevice.parse(a.getJSONObject(it)) }.getOrNull() }
            }.getOrDefault(emptyList()),
        )
    }

    @Synchronized
    private fun set(list: List<SavedDevice>, notifyChange: Boolean = true) {
        val sorted = dedup(list)
        _flow.value = sorted
        JsonFile.write(file, JSONArray(sorted.map { it.toJson() }).toString())
        if (notifyChange) onChanged()
    }

    /** Keep saved devices and deletion tombstones within the active account's local namespace. */
    @Synchronized
    fun switchAccount(userId: String?) {
        if (!accountScoped || userId == accountId) return
        val nextFile = scopedAccountFile(filesContext, "devices.json", true, userId)
        val nextDeletedFile = scopedAccountFile(filesContext, "deleted_devices.json", true, userId)
        if (userId != null) {
            migrateLegacyAccountFileOnce(filesContext, legacyFile, nextFile, "devices-account-migration-v1")
            val marker = File(filesContext.filesDir, "deleted-devices-account-migration-v1")
            if (!marker.exists()) {
                if (!nextDeletedFile.exists()) JsonFile.read(legacyDeletedFile)?.let { JsonFile.write(nextDeletedFile, it) }
                JsonFile.write(marker, "done")
            }
        }
        accountId = userId
        file = nextFile
        deletedFile = nextDeletedFile
        deleted = loadDeleted(nextDeletedFile)
        _flow.value = load(nextFile)
    }

    /** WebDAV 同步/恢复批量替换设备列表（不触发自动同步回环，不误删已有解锁凭据） */
    @Synchronized
    fun replaceAll(list: List<SavedDevice>) {
        val clean = dedup(list)
        clean.forEach { deleted.remove(it.code) }
        saveDeleted()
        set(clean, notifyChange = false)
    }

    fun get(code: String): SavedDevice? = _flow.value.firstOrNull { it.code == code }

    fun findByHostKey(hostKey: String?): SavedDevice? {
        val k = hostKey?.trim()?.lowercase().orEmpty()
        if (k.isEmpty()) return null
        return _flow.value.firstOrNull { it.hostKey?.trim()?.lowercase() == k }
    }

    /** 连上了：记下（或者更新）这台设备；自动按 code 与 hostKey 去重（中转配对 / 局域网 / Tailscale 不产生重复设备） */
    @Synchronized
    fun connected(code: String, hostName: String, hostOs: String, resume: String, hostKey: String?) {
        val normKey = hostKey?.takeIf { it.isNotBlank() }
        val matches = _flow.value.filter { isSameDevice(it, code, normKey) }
        val old = matches.reduceOrNull { acc, cur -> mergeDevices(acc, cur) }
        val keepCode = when {
            isSixDigitCode(code) -> code
            old != null && isSixDigitCode(old.code) -> old.code
            else -> code
        }
        if (deleted.remove(code) != null || deleted.remove(keepCode) != null) saveDeleted()
        val d = (old ?: SavedDevice(keepCode)).copy(
            code = keepCode,
            hostName = hostName.ifBlank { old?.hostName ?: "" },
            hostOs = hostOs.ifBlank { old?.hostOs ?: "" },
            resume = resume.takeIf { it.isNotBlank() } ?: old?.resume,
            lastUsed = System.currentTimeMillis(),
            hostKey = normKey ?: old?.hostKey,
        )
        set(_flow.value.filterNot { isSameDevice(it, code, normKey) || it.code == keepCode } + d)
    }

    @Synchronized
    fun rename(code: String, alias: String?) {
        val now = System.currentTimeMillis()
        set(_flow.value.map {
            if (it.code == code) it.copy(alias = alias?.trim()?.ifEmpty { null }, lastUsed = maxOf(it.lastUsed, now))
            else it
        })
    }

    @Synchronized
    fun setGroup(code: String, group: String?) {
        val clean = group?.trim()?.ifEmpty { null }
        val now = System.currentTimeMillis()
        set(_flow.value.map {
            if (it.code == code) it.copy(group = clean, lastUsed = maxOf(it.lastUsed, now))
            else it
        })
    }

    @Synchronized
    fun renameGroup(oldGroup: String, newGroup: String?) {
        val src = oldGroup.trim()
        if (src.isEmpty()) return
        val dst = newGroup?.trim()?.ifEmpty { null }
        val now = System.currentTimeMillis()
        set(_flow.value.map {
            if ((it.group?.trim() ?: "") == src) it.copy(group = dst, lastUsed = maxOf(it.lastUsed, now))
            else it
        })
    }

    @Synchronized
    fun setSwapCtrlCommand(code: String, on: Boolean) {
        set(_flow.value.map { if (it.code == code) it.copy(swapCtrlCommand = on) else it })
    }

    @Synchronized
    fun setUnlockOptions(
        code: String,
        autoUnlock: Boolean,
        unlockAutoSubmit: Boolean,
        unlockMethod: UnlockMethod = UnlockMethod.AUTO,
        hostKey: String? = null,
        hostName: String = "",
        hostOs: String = "Windows",
    ) {
        val now = System.currentTimeMillis()
        val cur = _flow.value
        val exists = cur.any { it.code == code }
        val next = if (exists) {
            cur.map {
                if (it.code == code) {
                    it.copy(
                        autoUnlock = autoUnlock,
                        unlockAutoSubmit = unlockAutoSubmit,
                        unlockMethod = unlockMethod,
                        hostKey = hostKey?.takeIf { k -> k.isNotBlank() } ?: it.hostKey,
                        lastUsed = maxOf(it.lastUsed, now),
                    )
                } else it
            }
        } else {
            cur + SavedDevice(
                code = code,
                hostName = hostName,
                hostOs = hostOs,
                lastUsed = now,
                hostKey = hostKey?.takeIf { it.isNotBlank() },
                autoUnlock = autoUnlock,
                unlockAutoSubmit = unlockAutoSubmit,
                unlockMethod = unlockMethod,
            )
        }
        set(next)
    }

    @Synchronized
    fun delete(code: String) {
        deleted[code] = System.currentTimeMillis()
        saveDeleted()
        set(_flow.value.filter { it.code != code })
        onRemoved(code)
    }

    /** 撤销删除 */
    @Synchronized
    fun restore(d: SavedDevice) {
        if (deleted.remove(d.code) != null) saveDeleted()
        set(_flow.value.filter { it.code != d.code } + d)
    }

    @Synchronized
    fun clear() {
        val now = System.currentTimeMillis()
        _flow.value.forEach { deleted[it.code] = now }
        saveDeleted()
        set(emptyList())
        onCleared()
    }

    companion object {
        const val MAX = 50
    }
}

/** 本机作为被控端时服务器分配的控制码和取回它用的密钥 */
data class HostCode(val code: Int, val secret: String)

class HostCodeStore(context: Context) {
    private val file = File(context.filesDir, "host.json")

    @Synchronized
    fun load(): HostCode? = JsonFile.read(file)?.let {
        runCatching {
            val o = JSONObject(it)
            HostCode(o.getInt("code"), o.getString("secret"))
        }.getOrNull()
    }

    @Synchronized
    fun save(c: HostCode?) {
        if (c == null) {
            AtomicFile(file).delete()
        } else {
            JsonFile.write(file, JSONObject().put("code", c.code).put("secret", c.secret).toString())
        }
    }
}

/** 配对过的一个控制端（`key`：它在端到端握手里的公钥；`since`：配对的时间，Unix 毫秒） */
data class PairedDevice(val key: String, val name: String, val since: Long, val accountId: String? = null)

/**
 * 本机作为被控端的配对状态：配对码、有人多次输错之后暂停了没有、配对过的控制端。
 * JSON 的格式和 Rust 的 `airhand_link::host::PairingState` 一样：规则都在 Rust 那边，这里只保存和显示
 */
data class Pairing(val code: String, val locked: Boolean, val paired: List<PairedDevice>) {
    fun toJson(): JSONObject = JSONObject()
        .put("code", code)
        .put("locked", locked)
        .put("paired", JSONArray(paired.map { JSONObject().put("key", it.key).put("name", it.name).put("since", it.since).put("account_id", it.accountId ?: JSONObject.NULL) }))

    companion object {
        fun parse(o: JSONObject): Pairing {
            val list = o.optJSONArray("paired") ?: JSONArray()
            return Pairing(
                code = o.optString("code"),
                locked = o.optBoolean("locked"),
                paired = (0 until list.length()).mapNotNull { i ->
                    list.optJSONObject(i)?.let { PairedDevice(it.optString("key"), it.optString("name"), it.optLong("since"), it.opt("account_id") as? String) }
                },
            )
        }
    }
}

/**
 * 配对状态（`pairing.json`）。共享的时候由 Rust 维护：每次变化发 `pairing` 事件，这里保存下来，下次开始共享时传回去。
 * 没在共享时才直接改它（忘掉配对过的、更换控制码时一起重来）
 */
class PairingStore(context: Context) {
    private val file = File(context.filesDir, "pairing.json")
    private val _flow = MutableStateFlow(load())
    val flow: StateFlow<Pairing?> = _flow.asStateFlow()
    val value: Pairing? get() = _flow.value

    private fun load(): Pairing? = JsonFile.read(file)?.let { runCatching { Pairing.parse(JSONObject(it)) }.getOrNull() }

    /** `null`：全部重来（下次开始共享时生成新的配对码，配对过的都忘掉） */
    @Synchronized
    fun save(p: Pairing?) {
        if (p == null) AtomicFile(file).delete() else JsonFile.write(file, p.toJson().toString())
        _flow.value = p
    }

    /** 忘掉配对过的控制端（配对码不变） */
    @Synchronized
    fun forget() {
        value?.let { save(it.copy(paired = emptyList())) }
    }
}
