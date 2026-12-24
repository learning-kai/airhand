package app.airhand.android.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color as AndroidColor
import android.graphics.pdf.PdfRenderer
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.provider.OpenableColumns
import android.util.Base64
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.Send
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.CreateNewFolder
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.DesktopWindows
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.History
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.KeyboardArrowDown
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material.icons.outlined.PictureInPictureAlt
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material.icons.outlined.UploadFile
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.neverEqualPolicy
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat
import app.airhand.android.AirhandApp
import app.airhand.android.R
import app.airhand.android.controller.RemoteSession
import app.airhand.android.core.ClipFiles
import app.airhand.android.core.Code
import app.airhand.android.core.OsKind
import app.airhand.android.data.SavedDevice
import app.airhand.android.ui.session.SessionActivity
import app.airhand.android.ui.theme.LocalAirhandDark
import app.airhand.android.ui.theme.Mono
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger

internal tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}

/**
 * Activity 根容器级全屏覆盖宿主：
 * 直接渲染在 Activity 自己的 Window（已启用 enableEdgeToEdge + adjustResize）内，
 * 彻底绕开小米 HyperOS / MIUI / Android 15 浮动 Dialog 窗口状态栏下移与底部输入框被手势栏遮挡的系统缺陷。
 */
class FullScreenToolOverlayController {
    var owner by mutableStateOf<Any?>(null)
    var content by mutableStateOf<(@Composable () -> Unit)?>(null, neverEqualPolicy())
    var revision by mutableIntStateOf(0)
}

val LocalFullScreenToolOverlay = staticCompositionLocalOf<FullScreenToolOverlayController?> { null }

@Composable
fun FullScreenToolOverlayHost(
    inSessionActivity: Boolean = false,
    content: @Composable () -> Unit,
) {
    val controller = remember { FullScreenToolOverlayController() }
    val app = AirhandApp.instance
    CompositionLocalProvider(LocalFullScreenToolOverlay provides controller) {
        Box(Modifier.fillMaxSize()) {
            content()
            FullScreenToolOverlaySlot(controller)
            GlobalLiveTerminalOverlay(app.terminal)
            GlobalSshWorkspaceOverlay(app.ssh)
            SuspendedSessionsDock(app = app, inSessionActivity = inSessionActivity)
        }
    }
}

@Composable
private fun FullScreenToolOverlaySlot(controller: FullScreenToolOverlayController) {
    val overlay = controller.content ?: return
    // 在独立 RecomposeScope 内订阅 revision，避免主内容循环重组，同时绕过 Compose 复用同一 ComposableLambdaImpl 引用导致的更新丢失
    val rev = controller.revision
    key(controller.owner) {
        Box(Modifier.fillMaxSize()) {
            if (rev >= 0) overlay()
        }
    }
}

@Composable
private fun FullScreenModalContainer(
    onDismiss: () -> Unit,
    darkBars: Boolean,
    content: @Composable () -> Unit,
) {
    val host = LocalFullScreenToolOverlay.current
    if (host != null) {
        val token = remember { Any() }
        val dismissState = rememberUpdatedState(onDismiss)
        // 必须使用 neverEqualPolicy：Compose 编译器会复用同一个 ComposableLambdaImpl 实例并原地改写 _block，
        // 若用默认 rememberUpdatedState（结构相等）会导致 state 认为值未变而吞掉覆盖层重组！
        val contentHolder = remember { mutableStateOf(content, neverEqualPolicy()) }
        contentHolder.value = content
        val ctx = LocalContext.current
        SideEffect {
            if (host.owner === token) {
                host.revision++
            }
        }
        DisposableEffect(host, darkBars) {
            val window = ctx.findActivity()?.window
            val insetsCtrl = window?.let { WindowCompat.getInsetsController(it, it.decorView) }
            val prevLightStatus = insetsCtrl?.isAppearanceLightStatusBars
            val prevLightNav = insetsCtrl?.isAppearanceLightNavigationBars
            if (insetsCtrl != null) {
                insetsCtrl.isAppearanceLightStatusBars = !darkBars
                insetsCtrl.isAppearanceLightNavigationBars = !darkBars
            }
            host.owner = token
            host.content = {
                BackHandler(onBack = { dismissState.value() })
                Box(
                    Modifier
                        .fillMaxSize()
                        .clickable(
                            interactionSource = remember { MutableInteractionSource() },
                            indication = null,
                        ) {},
                ) {
                    contentHolder.value()
                }
            }
            host.revision++
            onDispose {
                if (host.owner === token) {
                    host.owner = null
                    host.content = null
                    host.revision++
                    if (insetsCtrl != null && prevLightStatus != null && prevLightNav != null) {
                        insetsCtrl.isAppearanceLightStatusBars = prevLightStatus
                        insetsCtrl.isAppearanceLightNavigationBars = prevLightNav
                    }
                }
            }
        }
    } else {
        Dialog(
            onDismissRequest = onDismiss,
            properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
        ) {
            val view = LocalView.current
            SideEffect {
                val window = (view.parent as? DialogWindowProvider)?.window ?: return@SideEffect
                WindowCompat.setDecorFitsSystemWindows(window, false)
                @Suppress("DEPRECATION")
                window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
                WindowCompat.getInsetsController(window, window.decorView).apply {
                    isAppearanceLightStatusBars = !darkBars
                    isAppearanceLightNavigationBars = !darkBars
                }
            }
            content()
        }
    }
}

private const val FS_CHUNK = 192 * 1024
private const val PREVIEW_TEXT_LIMIT = 512 * 1024L
private const val PREVIEW_MEDIA_LIMIT = 24 * 1024 * 1024L
private const val TERM_MAX_CHARS = 100_000

internal data class RemoteFsRoot(val label: String, val path: String, val kind: String)
private data class RemoteFsEntry(
    val name: String,
    val path: String,
    val isDir: Boolean,
    val size: Long,
    val mtime: Long?,
)

private enum class AndroidPreviewKind { IMAGE, TEXT, PDF, MEDIA }

private val IMG_EXTS = setOf("png", "jpg", "jpeg", "webp", "gif", "bmp", "ico")
private val PDF_EXTS = setOf("pdf")
private val MEDIA_EXTS = setOf("mp3", "wav", "ogg", "m4a", "flac", "aac", "mp4", "webm", "mov", "mkv")
private val TEXT_EXTS = setOf(
    "txt", "md", "markdown", "json", "jsonc", "jsonl", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf",
    "log", "csv", "tsv", "env", "properties", "rs", "ts", "tsx", "js", "jsx", "py", "kt", "kts", "java",
    "c", "h", "cpp", "hpp", "cs", "go", "rb", "php", "sh", "bash", "ps1", "bat", "cmd", "sql", "html", "css",
)

private fun previewKindFor(name: String): AndroidPreviewKind? {
    val ext = name.substringAfterLast('.', "").lowercase()
    if (ext in IMG_EXTS) return AndroidPreviewKind.IMAGE
    if (ext in PDF_EXTS) return AndroidPreviewKind.PDF
    if (ext in MEDIA_EXTS) return AndroidPreviewKind.MEDIA
    if (ext in TEXT_EXTS) return AndroidPreviewKind.TEXT
    val low = name.lowercase()
    if (low in setOf("readme", "license", "makefile", "dockerfile", "hosts")) return AndroidPreviewKind.TEXT
    return null
}

private fun fmtSize(n: Long): String = when {
    n < 1024L -> "$n B"
    n < 1024L * 1024L -> "${"%.1f".format(n / 1024.0)} KB"
    n < 1024L * 1024L * 1024L -> "${"%.1f".format(n / (1024.0 * 1024.0))} MB"
    else -> "${"%.2f".format(n / (1024.0 * 1024.0 * 1024.0))} GB"
}

private fun joinPath(dir: String, name: String, sep: String): String {
    if (dir.isEmpty()) return name
    return if (dir.endsWith("/") || dir.endsWith("\\")) "$dir$name" else "$dir$sep$name"
}

private class ToolLinkHandle(
    val session: RemoteSession,
    val owned: Boolean,
) {
    private val nextReq = AtomicInteger(1)
    private val pending = ConcurrentHashMap<Int, CompletableDeferred<JSONObject>>()

    fun onFsResp(reqId: Int, resp: JSONObject) {
        pending.remove(reqId)?.complete(resp)
    }

    fun failAll(msg: String) {
        val keys = pending.keys().toList()
        for (k in keys) {
            pending.remove(k)?.completeExceptionally(IllegalStateException(msg))
        }
    }

    suspend fun fsCall(req: JSONObject, timeoutMs: Long = 25_000L): JSONObject = withContext(Dispatchers.IO) {
        val id = nextReq.getAndIncrement()
        val def = CompletableDeferred<JSONObject>()
        pending[id] = def
        if (!session.sendFs(id, req)) {
            pending.remove(id)
            throw IllegalStateException("send failed")
        }
        try {
            withTimeout(timeoutMs) { def.await() }
        } catch (e: Exception) {
            pending.remove(id)
            throw e
        }
    }

    suspend fun readFileAll(
        path: String,
        maxBytes: Long? = null,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
    ): Triple<ByteArray, Long, Boolean> = withContext(Dispatchers.IO) {
        val bos = ByteArrayOutputStream()
        var offset = 0L
        var total = 0L
        var truncated = false
        while (true) {
            val want = if (maxBytes != null) minOf(FS_CHUNK.toLong(), maxBytes - offset).toInt() else FS_CHUNK
            if (want <= 0) {
                truncated = offset < total
                break
            }
            val resp = fsCall(JSONObject().put("op", "read").put("path", path).put("offset", offset).put("len", want))
            when (resp.optString("kind")) {
                "err" -> throw IllegalStateException(resp.optString("message", "read error"))
                "data" -> {
                    total = resp.optLong("total", total)
                    val b64 = resp.optString("data", "")
                    val chunk = if (b64.isNotEmpty()) Base64.decode(b64, Base64.DEFAULT) else ByteArray(0)
                    if (chunk.isNotEmpty()) {
                        bos.write(chunk)
                        offset += chunk.size
                    }
                    onProgress(offset, total)
                    if (resp.optBoolean("eof") || chunk.isEmpty()) break
                    if (maxBytes != null && offset >= maxBytes) {
                        truncated = offset < total
                        break
                    }
                }
                else -> throw IllegalStateException("unexpected response")
            }
        }
        Triple(bos.toByteArray(), total, truncated)
    }

    suspend fun uploadBytes(
        remotePath: String,
        bytes: ByteArray,
        onProgress: (Long, Long) -> Unit = { _, _ -> },
    ) = withContext(Dispatchers.IO) {
        val total = bytes.size.toLong()
        if (bytes.isEmpty()) {
            val r = fsCall(
                JSONObject().put("op", "write").put("path", remotePath).put("offset", 0).put("data", "").put("truncate", true),
            )
            if (r.optString("kind") == "err") throw IllegalStateException(r.optString("message"))
            onProgress(0L, 0L)
            return@withContext
        }
        var offset = 0
        while (offset < bytes.size) {
            val end = minOf(bytes.size, offset + FS_CHUNK)
            val slice = bytes.copyOfRange(offset, end)
            val b64 = Base64.encodeToString(slice, Base64.NO_WRAP)
            val r = fsCall(
                JSONObject()
                    .put("op", "write")
                    .put("path", remotePath)
                    .put("offset", offset.toLong())
                    .put("data", b64)
                    .put("truncate", offset == 0),
            )
            if (r.optString("kind") == "err") throw IllegalStateException(r.optString("message"))
            offset = end
            onProgress(offset.toLong(), total)
        }
    }

    fun close() {
        failAll("closed")
        if (owned) session.close()
    }
}

private suspend fun acquireToolLink(app: AirhandApp, device: SavedDevice): Result<ToolLinkHandle> =
    withContext(Dispatchers.IO) {
        val cur = app.session.value
        val sameLive = cur != null &&
            cur.phase.value == RemoteSession.Phase.Live &&
            (cur.code == device.code || (device.hostKey != null && cur.hostKey.equals(device.hostKey, ignoreCase = true)))
        if (sameLive) {
            return@withContext Result.success(ToolLinkHandle(cur!!, owned = false))
        }
        val direct = device.code.takeIf { it.contains(':') }
        val temp = RemoteSession(
            app,
            code = device.code,
            resume = device.resume,
            initialViewOnly = false,
            hostKey = device.hostKey,
            directAddr = direct,
            transferOnly = true,
        )
        temp.start()
        val deadline = SystemClock.elapsedRealtime() + 14_000L
        while (SystemClock.elapsedRealtime() < deadline) {
            when (val p = temp.phase.value) {
                RemoteSession.Phase.Live -> return@withContext Result.success(ToolLinkHandle(temp, owned = true))
                is RemoteSession.Phase.Failed -> {
                    temp.close()
                    return@withContext Result.failure(IllegalStateException(Messages.problem(app, p.reason)))
                }
                is RemoteSession.Phase.Ended -> {
                    temp.close()
                    return@withContext Result.failure(IllegalStateException(Messages.problem(app, p.reason)))
                }
                is RemoteSession.Phase.WaitingHost -> {
                    temp.close()
                    return@withContext Result.failure(IllegalStateException(app.getString(R.string.device_waiting)))
                }
                RemoteSession.Phase.Closed -> {
                    temp.close()
                    return@withContext Result.failure(IllegalStateException("closed"))
                }
                else -> delay(80L)
            }
        }
        temp.close()
        Result.failure(IllegalStateException("timeout"))
    }

private sealed interface AndroidPreviewState {
    data class Loading(val entry: RemoteFsEntry, val progress: String) : AndroidPreviewState
    data class TextDoc(val entry: RemoteFsEntry, val text: String, val truncated: Boolean) : AndroidPreviewState
    data class ImageDoc(val entry: RemoteFsEntry, val bitmap: Bitmap) : AndroidPreviewState
    data class PdfDoc(val entry: RemoteFsEntry, val pages: List<Bitmap>) : AndroidPreviewState
    data class Error(val entry: RemoteFsEntry, val message: String) : AndroidPreviewState
}

/**
 * 远端资源管理器对话框：支持访问远端盘符、快捷目录、任意路径输入，支持上传/下载/新建文件夹/重命名/删除，
 * 并内置图片、文本/代码、PDF 的直接在线预览（音视频与其它格式一键下载后调用系统应用打开）。
 */
@Composable
fun RemoteExplorerDialog(
    device: SavedDevice,
    onDismiss: () -> Unit,
    onOpenTerminal: ((String) -> Unit)? = null,
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()

    var handle by remember { mutableStateOf<ToolLinkHandle?>(null) }
    var connecting by remember { mutableStateOf(true) }
    var errorMsg by remember { mutableStateOf<String?>(null) }
    var roots by remember { mutableStateOf<List<RemoteFsRoot>>(emptyList()) }
    var sep by remember { mutableStateOf("\\") }
    var cwd by remember { mutableStateOf("") }
    var pathInput by remember { mutableStateOf("") }
    var parentPath by remember { mutableStateOf<String?>(null) }
    var entries by remember { mutableStateOf<List<RemoteFsEntry>>(emptyList()) }
    var loadingList by remember { mutableStateOf(false) }
    var busyText by remember { mutableStateOf<String?>(null) }
    var mkdirOpen by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf<RemoteFsEntry?>(null) }
    var deleting by remember { mutableStateOf<RemoteFsEntry?>(null) }
    var preview by remember { mutableStateOf<AndroidPreviewState?>(null) }

    fun loadDir(path: String) {
        val h = handle ?: return
        scope.launch {
            loadingList = true
            errorMsg = null
            runCatching {
                val resp = h.fsCall(JSONObject().put("op", "list").put("path", path))
                when (resp.optString("kind")) {
                    "err" -> errorMsg = resp.optString("message", "error")
                    "listing" -> {
                        val nextPath = resp.optString("path", path)
                        cwd = nextPath
                        pathInput = nextPath
                        parentPath = if (resp.isNull("parent")) null else resp.optString("parent")
                        val arr = resp.optJSONArray("entries")
                        val list = ArrayList<RemoteFsEntry>(arr?.length() ?: 0)
                        if (arr != null) {
                            for (i in 0 until arr.length()) {
                                val o = arr.optJSONObject(i) ?: continue
                                list.add(
                                    RemoteFsEntry(
                                        name = o.optString("name"),
                                        path = o.optString("path"),
                                        isDir = o.optBoolean("isDir"),
                                        size = o.optLong("size"),
                                        mtime = if (o.isNull("mtime")) null else o.optLong("mtime"),
                                    ),
                                )
                            }
                        }
                        entries = list
                    }
                }
            }.onFailure { errorMsg = it.message ?: "error" }
            loadingList = false
        }
    }

    fun downloadAndOpen(entry: RemoteFsEntry, openAfter: Boolean) {
        val h = handle ?: return
        if (busyText != null) return
        scope.launch {
            busyText = "${entry.name} 0%"
            runCatching {
                val (bytes, _, _) = h.readFileAll(entry.path) { done, total ->
                    val pct = if (total > 0) ((done * 100L) / total).toInt().coerceIn(0, 100) else 100
                    scope.launch(Dispatchers.Main) { busyText = "${entry.name} $pct%" }
                }
                val uri = withContext(Dispatchers.IO) {
                    ClipFiles.saveStreamToDownloads(ctx, emptyList(), entry.name) { it.write(bytes) }
                } ?: error("save failed")
                Toast.makeText(ctx, ctx.getString(R.string.explorer_downloaded, entry.name), Toast.LENGTH_SHORT).show()
                if (openAfter) {
                    if (!ClipFiles.openUri(ctx, uri.toString())) {
                        Toast.makeText(ctx, R.string.transfer_cannot_open, Toast.LENGTH_SHORT).show()
                    }
                }
            }.onFailure { errorMsg = it.message ?: "download failed" }
            busyText = null
        }
    }

    fun openPreview(entry: RemoteFsEntry) {
        val kind = previewKindFor(entry.name)
        if (kind == null || kind == AndroidPreviewKind.MEDIA) {
            downloadAndOpen(entry, openAfter = true)
            return
        }
        val h = handle ?: return
        val limit = if (kind == AndroidPreviewKind.TEXT) PREVIEW_TEXT_LIMIT else PREVIEW_MEDIA_LIMIT
        if (kind != AndroidPreviewKind.TEXT && entry.size > limit) {
            preview = AndroidPreviewState.Error(entry, ctx.getString(R.string.explorer_preview_too_large, fmtSize(limit)))
            return
        }
        preview = AndroidPreviewState.Loading(entry, "0%")
        scope.launch {
            runCatching {
                val (bytes, _, truncated) = h.readFileAll(entry.path, maxBytes = limit) { done, total ->
                    val pct = if (total > 0) ((done * 100L) / total).toInt().coerceIn(0, 100) else 100
                    scope.launch(Dispatchers.Main) {
                        if (preview is AndroidPreviewState.Loading) {
                            preview = AndroidPreviewState.Loading(entry, "$pct%")
                        }
                    }
                }
                when (kind) {
                    AndroidPreviewKind.TEXT -> {
                        preview = AndroidPreviewState.TextDoc(entry, String(bytes, Charsets.UTF_8), truncated)
                    }
                    AndroidPreviewKind.IMAGE -> {
                        val bmp = withContext(Dispatchers.Default) {
                            BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
                        } ?: error("decode image failed")
                        preview = AndroidPreviewState.ImageDoc(entry, bmp)
                    }
                    AndroidPreviewKind.PDF -> {
                        val pages = withContext(Dispatchers.IO) {
                            val tmp = File(ctx.cacheDir, "airhand_preview_${System.currentTimeMillis()}.pdf")
                            try {
                                tmp.writeBytes(bytes)
                                val pfd = ParcelFileDescriptor.open(tmp, ParcelFileDescriptor.MODE_READ_ONLY)
                                pfd.use { fd ->
                                    PdfRenderer(fd).use { renderer ->
                                        val count = minOf(renderer.pageCount, 20)
                                        (0 until count).map { idx ->
                                            renderer.openPage(idx).use { page ->
                                                val scale = (1080f / page.width.coerceAtLeast(1)).coerceIn(1f, 2f)
                                                val w = (page.width * scale).toInt().coerceAtLeast(1)
                                                val hPx = (page.height * scale).toInt().coerceAtLeast(1)
                                                val bmp = Bitmap.createBitmap(w, hPx, Bitmap.Config.ARGB_8888)
                                                bmp.eraseColor(AndroidColor.WHITE)
                                                page.render(bmp, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                                                bmp
                                            }
                                        }
                                    }
                                }
                            } finally {
                                tmp.delete()
                            }
                        }
                        preview = AndroidPreviewState.PdfDoc(entry, pages)
                    }
                    AndroidPreviewKind.MEDIA -> Unit
                }
            }.onFailure {
                preview = AndroidPreviewState.Error(entry, it.message ?: "preview failed")
            }
        }
    }

    val uploadLauncher = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris: List<Uri> ->
        if (uris.isEmpty() || cwd.isEmpty()) return@rememberLauncherForActivityResult
        val h = handle ?: return@rememberLauncherForActivityResult
        scope.launch {
            runCatching {
                var uploaded = 0
                for (uri in uris) {
                    val name = withContext(Dispatchers.IO) {
                        var found: String? = null
                        ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                            if (c.moveToFirst()) found = c.getString(0)
                        }
                        found ?: uri.lastPathSegment?.substringAfterLast('/') ?: "file_${System.currentTimeMillis()}"
                    }
                    val bytes = withContext(Dispatchers.IO) {
                        ctx.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: ByteArray(0)
                    }
                    busyText = "$name 0%"
                    h.uploadBytes(joinPath(cwd, name, sep), bytes) { done, total ->
                        val pct = if (total > 0) ((done * 100L) / total).toInt().coerceIn(0, 100) else 100
                        scope.launch(Dispatchers.Main) { busyText = "$name $pct%" }
                    }
                    uploaded++
                }
                Toast.makeText(ctx, ctx.getString(R.string.explorer_uploaded, uploaded), Toast.LENGTH_SHORT).show()
                loadDir(cwd)
            }.onFailure { errorMsg = it.message ?: "upload failed" }
            busyText = null
        }
    }

    LaunchedEffect(device.code) {
        connecting = true
        errorMsg = null
        val res = acquireToolLink(app, device)
        if (res.isFailure) {
            errorMsg = res.exceptionOrNull()?.message ?: "connect failed"
            connecting = false
            return@LaunchedEffect
        }
        val h = res.getOrThrow()
        handle = h
        launch(start = CoroutineStart.UNDISPATCHED) {
            h.session.fsEvents.collect { (id, resp) -> h.onFsResp(id, resp) }
        }
        runCatching {
            val r = h.fsCall(JSONObject().put("op", "roots"))
            if (r.optString("kind") == "roots") {
                sep = r.optString("sep", "\\")
                val home = r.optString("home", "")
                val arr = r.optJSONArray("roots")
                val list = ArrayList<RemoteFsRoot>()
                if (arr != null) {
                    for (i in 0 until arr.length()) {
                        val o = arr.optJSONObject(i) ?: continue
                        list.add(RemoteFsRoot(o.optString("label"), o.optString("path"), o.optString("kind")))
                    }
                }
                roots = list
                connecting = false
                loadDir(home.ifBlank { list.firstOrNull()?.path ?: "" })
            } else {
                errorMsg = r.optString("message", "roots failed")
                connecting = false
            }
        }.onFailure {
            errorMsg = it.message ?: "error"
            connecting = false
        }
    }

    DisposableEffect(Unit) {
        onDispose { handle?.close() }
    }

    val darkTheme = isSystemInDarkTheme()
    FullScreenModalContainer(
        onDismiss = onDismiss,
        darkBars = darkTheme,
    ) {
        Surface(
            modifier = Modifier.fillMaxSize(),
            color = MaterialTheme.colorScheme.background,
        ) {
            Box(
                Modifier
                    .fillMaxSize()
                    .statusBarsPadding()
                    .navigationBarsPadding()
                    .imePadding(),
            ) {
                Column(Modifier.fillMaxSize()) {
                    // 顶栏
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 10.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        IconButton(onClick = onDismiss) {
                            Icon(Icons.AutoMirrored.Outlined.ArrowBack, stringResource(R.string.close))
                        }
                        Column(Modifier.weight(1f)) {
                            Text(
                                "${stringResource(R.string.explorer_title)} · ${device.title().ifBlank { Code.format(device.code) }}",
                                style = MaterialTheme.typography.titleMedium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (busyText != null) {
                                Text(busyText!!, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
                            }
                        }
                        if (onOpenTerminal != null) {
                            IconButton(onClick = { onOpenTerminal(cwd) }) {
                                Icon(Icons.Outlined.Terminal, stringResource(R.string.terminal_title))
                            }
                        }
                        IconButton(enabled = !connecting && cwd.isNotEmpty() && busyText == null, onClick = { mkdirOpen = true }) {
                            Icon(Icons.Outlined.CreateNewFolder, stringResource(R.string.explorer_mkdir))
                        }
                        IconButton(
                            enabled = !connecting && cwd.isNotEmpty() && busyText == null,
                            onClick = { uploadLauncher.launch(arrayOf("*/*")) },
                        ) {
                            Icon(Icons.Outlined.UploadFile, stringResource(R.string.explorer_upload))
                        }
                    }

                    // 任意路径输入框 + 上一级/刷新
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 12.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        OutlinedButton(
                            onClick = { parentPath?.let { loadDir(it) } },
                            enabled = !connecting && parentPath != null,
                            contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                            shape = RoundedCornerShape(10.dp),
                        ) {
                            Text("↑")
                        }
                        OutlinedTextField(
                            value = pathInput,
                            onValueChange = { pathInput = it },
                            singleLine = true,
                            textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = Mono),
                            placeholder = { Text(stringResource(R.string.explorer_path_hint), fontSize = 12.sp) },
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go),
                            keyboardActions = KeyboardActions(onGo = { loadDir(pathInput) }),
                            modifier = Modifier.weight(1f),
                        )
                        Button(
                            onClick = { loadDir(pathInput) },
                            enabled = !connecting && !loadingList,
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                            shape = RoundedCornerShape(10.dp),
                        ) {
                            Text(stringResource(R.string.explorer_go))
                        }
                        IconButton(enabled = !connecting && !loadingList, onClick = { loadDir(cwd) }) {
                            Icon(Icons.Outlined.Refresh, null)
                        }
                    }

                    // 快捷目录与盘符栏
                    if (roots.isNotEmpty()) {
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .horizontalScroll(rememberScrollState())
                                .padding(horizontal = 12.dp, vertical = 4.dp),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            roots.forEach { r ->
                                val label = when {
                                    r.kind == "shortcut" && r.label == "Desktop" -> stringResource(R.string.explorer_root_desktop)
                                    r.kind == "shortcut" && r.label == "Downloads" -> stringResource(R.string.explorer_root_downloads)
                                    r.kind == "shortcut" && r.label == "Documents" -> stringResource(R.string.explorer_root_documents)
                                    r.kind == "shortcut" && r.label == "Home" -> stringResource(R.string.explorer_root_home)
                                    else -> r.label
                                }
                                FilterChip(
                                    selected = cwd.equals(r.path, ignoreCase = true),
                                    onClick = { loadDir(r.path) },
                                    label = { Text(label, maxLines = 1) },
                                )
                            }
                        }
                    }

                    if (errorMsg != null) {
                        Surface(
                            color = MaterialTheme.colorScheme.errorContainer,
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
                            shape = RoundedCornerShape(10.dp),
                        ) {
                            Row(Modifier.padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                                Text(errorMsg!!, color = MaterialTheme.colorScheme.onErrorContainer, style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                                IconButton(onClick = { errorMsg = null }, modifier = Modifier.size(24.dp)) {
                                    Icon(Icons.Outlined.Close, null, Modifier.size(16.dp))
                                }
                            }
                        }
                    }

                    HorizontalDivider()

                    when {
                        connecting || loadingList -> {
                            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                CircularProgressIndicator()
                            }
                        }
                        entries.isEmpty() -> {
                            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                Text(stringResource(R.string.explorer_empty), color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                        else -> {
                            LazyColumn(Modifier.fillMaxSize()) {
                                items(entries, key = { it.path }) { entry ->
                                    var rowMenu by remember { mutableStateOf(false) }
                                    val canPreview = !entry.isDir && previewKindFor(entry.name) != null
                                    Row(
                                        Modifier
                                            .fillMaxWidth()
                                            .clickable {
                                                if (entry.isDir) loadDir(entry.path)
                                                else if (canPreview) openPreview(entry)
                                                else downloadAndOpen(entry, openAfter = true)
                                            }
                                            .padding(start = 16.dp, end = 6.dp, top = 10.dp, bottom = 10.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        Icon(
                                            if (entry.isDir) Icons.Outlined.Folder else Icons.Outlined.Description,
                                            null,
                                            tint = if (entry.isDir) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                                            modifier = Modifier.size(22.dp),
                                        )
                                        Spacer(Modifier.width(12.dp))
                                        Column(Modifier.weight(1f)) {
                                            Text(entry.name, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                            if (!entry.isDir) {
                                                Text(fmtSize(entry.size), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                            }
                                        }
                                        Box {
                                            IconButton(onClick = { rowMenu = true }) {
                                                Icon(Icons.Outlined.MoreVert, null)
                                            }
                                            DropdownMenu(expanded = rowMenu, onDismissRequest = { rowMenu = false }) {
                                                if (canPreview) {
                                                    DropdownMenuItem(
                                                        text = { Text(stringResource(R.string.explorer_preview)) },
                                                        leadingIcon = { Icon(Icons.Outlined.Visibility, null) },
                                                        onClick = { rowMenu = false; openPreview(entry) },
                                                    )
                                                }
                                                if (!entry.isDir) {
                                                    DropdownMenuItem(
                                                        text = { Text(stringResource(R.string.explorer_download)) },
                                                        leadingIcon = { Icon(Icons.Outlined.Download, null) },
                                                        onClick = { rowMenu = false; downloadAndOpen(entry, openAfter = false) },
                                                    )
                                                }
                                                DropdownMenuItem(
                                                    text = { Text(stringResource(R.string.explorer_rename)) },
                                                    leadingIcon = { Icon(Icons.Outlined.Edit, null) },
                                                    onClick = { rowMenu = false; renaming = entry },
                                                )
                                                DropdownMenuItem(
                                                    text = { Text(stringResource(R.string.explorer_delete), color = MaterialTheme.colorScheme.error) },
                                                    leadingIcon = { Icon(Icons.Outlined.DeleteOutline, null, tint = MaterialTheme.colorScheme.error) },
                                                    onClick = { rowMenu = false; deleting = entry },
                                                )
                                            }
                                        }
                                    }
                                    HorizontalDivider(Modifier.padding(start = 50.dp), thickness = 0.5.dp)
                                }
                            }
                        }
                    }
                }

                // 在线预览浮层（图片 / 文本与代码 / PDF 逐页渲染）
                preview?.let { p ->
                    val entry = when (p) {
                        is AndroidPreviewState.Loading -> p.entry
                        is AndroidPreviewState.TextDoc -> p.entry
                        is AndroidPreviewState.ImageDoc -> p.entry
                        is AndroidPreviewState.PdfDoc -> p.entry
                        is AndroidPreviewState.Error -> p.entry
                    }
                    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.surface) {
                        Column(Modifier.fillMaxSize()) {
                            Row(
                                Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                IconButton(onClick = { preview = null }) {
                                    Icon(Icons.AutoMirrored.Outlined.ArrowBack, stringResource(R.string.close))
                                }
                                Column(Modifier.weight(1f)) {
                                    Text(entry.name, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    Text(fmtSize(entry.size), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                                if (p is AndroidPreviewState.TextDoc) {
                                    IconButton(onClick = {
                                        app.clipboard.write(p.text)
                                        Toast.makeText(ctx, R.string.copied, Toast.LENGTH_SHORT).show()
                                    }) {
                                        Icon(Icons.Outlined.ContentCopy, stringResource(R.string.copy_code))
                                    }
                                }
                                IconButton(onClick = { downloadAndOpen(entry, openAfter = true) }) {
                                    Icon(Icons.Outlined.Download, stringResource(R.string.explorer_download))
                                }
                            }
                            HorizontalDivider()
                            Box(Modifier.fillMaxSize().padding(12.dp), contentAlignment = Alignment.Center) {
                                when (p) {
                                    is AndroidPreviewState.Loading -> {
                                        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                            CircularProgressIndicator()
                                            Text(p.progress, style = MaterialTheme.typography.bodySmall)
                                        }
                                    }
                                    is AndroidPreviewState.Error -> {
                                        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                                            Text(p.message, color = MaterialTheme.colorScheme.error)
                                            Button(onClick = { downloadAndOpen(p.entry, openAfter = true) }) {
                                                Text(stringResource(R.string.explorer_download))
                                            }
                                        }
                                    }
                                    is AndroidPreviewState.TextDoc -> {
                                        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
                                            if (p.truncated) {
                                                Text(
                                                    stringResource(R.string.explorer_preview_truncated),
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.colorScheme.primary,
                                                    modifier = Modifier.padding(bottom = 8.dp),
                                                )
                                            }
                                            Text(p.text, fontFamily = Mono, fontSize = 12.sp, lineHeight = 18.sp)
                                        }
                                    }
                                    is AndroidPreviewState.ImageDoc -> {
                                        Image(
                                            bitmap = p.bitmap.asImageBitmap(),
                                            contentDescription = p.entry.name,
                                            contentScale = ContentScale.Fit,
                                            modifier = Modifier.fillMaxSize(),
                                        )
                                    }
                                    is AndroidPreviewState.PdfDoc -> {
                                        LazyColumn(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                                            items(p.pages) { bmp ->
                                                Image(
                                                    bitmap = bmp.asImageBitmap(),
                                                    contentDescription = null,
                                                    contentScale = ContentScale.FillWidth,
                                                    modifier = Modifier.fillMaxWidth(),
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if (mkdirOpen) {
        EditTextDialog(
            title = stringResource(R.string.explorer_mkdir),
            initial = "",
            label = stringResource(R.string.explorer_mkdir),
            onDismiss = { mkdirOpen = false },
            onSave = { name ->
                mkdirOpen = false
                val clean = name.trim()
                if (clean.isNotEmpty() && cwd.isNotEmpty()) {
                    scope.launch {
                        val r = handle?.fsCall(JSONObject().put("op", "mkdir").put("path", joinPath(cwd, clean, sep)))
                        if (r?.optString("kind") == "err") errorMsg = r.optString("message")
                        else loadDir(cwd)
                    }
                }
            },
        )
    }

    renaming?.let { entry ->
        EditTextDialog(
            title = stringResource(R.string.explorer_rename),
            initial = entry.name,
            label = stringResource(R.string.explorer_rename),
            onDismiss = { renaming = null },
            onSave = { next ->
                renaming = null
                val clean = next.trim()
                if (clean.isNotEmpty() && clean != entry.name) {
                    scope.launch {
                        val base = cwd.ifBlank { entry.path.substringBeforeLast(sep, "") }
                        val r = handle?.fsCall(
                            JSONObject().put("op", "rename").put("from", entry.path).put("to", joinPath(base, clean, sep)),
                        )
                        if (r?.optString("kind") == "err") errorMsg = r.optString("message")
                        else loadDir(cwd)
                    }
                }
            },
        )
    }

    deleting?.let { entry ->
        ConfirmDialog(
            title = stringResource(R.string.explorer_delete),
            text = stringResource(R.string.explorer_delete_confirm, entry.name),
            confirm = stringResource(R.string.explorer_delete),
            destructive = true,
            onDismiss = { deleting = null },
            onConfirm = {
                deleting = null
                scope.launch {
                    val r = handle?.fsCall(JSONObject().put("op", "delete").put("path", entry.path))
                    if (r?.optString("kind") == "err") errorMsg = r.optString("message")
                    else loadDir(cwd)
                }
            },
        )
    }
}

private val TERM_BG = Color(0xFF0D1117)
private val TERM_BAR = Color(0xFF161B22)
private val TERM_CARD = Color(0xFF21262D)
private val TERM_BORDER = Color(0xFF30363D)
private val TERM_ACCENT = Color(0xFF3B82F6)
private val TERM_TEXT = Color(0xFFE6EDF3)
private val TERM_MUTED = Color(0xFF8B949E)
private const val DIRECT_SENTINEL = " "

/**
 * 全局常驻远端终端会话管理器（挂载于 AirhandApp）：
 * 支持挂起到后台持续运行 `codex` / 编译 / 脚本任务，并在应用内任意页面一键瞬时恢复，
 * 同时管理双输入模式（终端直输 / 命令栏）、管理员权限切换、1200 行滚动历史与命令历史。
 */
class LiveTerminalManager(private val app: AirhandApp) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    var device by mutableStateOf<SavedDevice?>(null)
        private set
    var minimized by mutableStateOf(false)
        private set
    var hasUnreadOutput by mutableStateOf(false)
        private set
    var status by mutableStateOf("idle")
        private set
    var shellPref by mutableStateOf("powershell")
        private set
    var elevated by mutableStateOf(false)
        private set
    var shellLabel by mutableStateOf("")
        private set
    var cwd by mutableStateOf("")
        private set
    var fontSizeSp by mutableIntStateOf(12)
    var directInput by mutableStateOf(false)
    var vt by mutableStateOf(VtScreen(cols = 64, rows = 24))
        private set
    var vtRev by mutableIntStateOf(0)
        private set
    val history = mutableStateListOf<String>()
    internal var quickRoots by mutableStateOf<List<RemoteFsRoot>>(emptyList())
        private set
    val dirCache = ConcurrentHashMap<String, List<RemoteDirEntry>>()

    val isActive: Boolean
        get() = device != null

    private var handle: ToolLinkHandle? = null
    private var connectJob: Job? = null
    private var resizeJob: Job? = null
    private var termId = 1
    private var termCols = 64
    private var termRows = 24
    private var lastSentSize: Pair<Int, Int>? = null
    private var initialCwd: String? = null
    private val utf8Decoder = Utf8StreamDecoder()

    fun open(target: SavedDevice, cwdHint: String? = null) {
        val existing = device
        if (existing != null && existing.code == target.code && status != "idle") {
            minimized = false
            hasUnreadOutput = false
            if (!cwdHint.isNullOrBlank() && cwdHint != cwd && status == "open") {
                changeDir(cwdHint)
            }
            return
        }
        closeHandleAsync()
        device = target
        minimized = false
        hasUnreadOutput = false
        initialCwd = cwdHint?.takeIf { it.isNotBlank() }
        cwd = initialCwd.orEmpty()
        shellPref = if (OsKind.of(target.hostOs) == OsKind.WINDOWS) "powershell" else ""
        elevated = false
        directInput = false
        termId++
        startSession()
    }

    fun resume() {
        if (device != null) {
            minimized = false
            hasUnreadOutput = false
        }
    }

    fun suspend() {
        if (device != null) {
            minimized = true
        }
    }

    fun close() {
        connectJob?.cancel()
        connectJob = null
        resizeJob?.cancel()
        resizeJob = null
        closeHandleAsync()
        device = null
        minimized = false
        hasUnreadOutput = false
        status = "idle"
        shellLabel = ""
        cwd = ""
        quickRoots = emptyList()
        dirCache.clear()
        vt = VtScreen(cols = termCols, rows = termRows)
        vtRev++
    }

    fun switchShell(next: String) {
        if (device == null || shellPref == next) return
        shellPref = next
        termId++
        startSession()
    }

    fun toggleElevated() {
        if (device == null) return
        elevated = !elevated
        termId++
        startSession()
    }

    fun restart() {
        if (device == null) return
        termId++
        startSession()
    }

    fun clearScreen() {
        vt.clear()
        vtRev++
        if (status == "open") sendBytes("\u000C")
    }

    fun recordHistory(cmd: String) {
        val trimmed = cmd.trim()
        if (trimmed.isEmpty()) return
        history.remove(trimmed)
        history.add(0, trimmed)
        if (history.size > 150) history.removeAt(history.lastIndex)
        val isWin = device?.let { OsKind.of(it.hostOs) == OsKind.WINDOWS } ?: false
        val nextCwd = predictCwdAfterCommand(cwd, trimmed, isWin)
        if (nextCwd != cwd) {
            cwd = nextCwd
            dirCache.clear()
        }
    }

    fun changeDir(targetPath: String) {
        val clean = targetPath.trim()
        if (clean.isEmpty() || status != "open") return
        val isWin = device?.let { OsKind.of(it.hostOs) == OsKind.WINDOWS } ?: false
        val cmd = if (isWin && shellPref == "cmd") "cd /d \"$clean\"" else "cd \"$clean\""
        sendBytes("$cmd\r")
        cwd = clean
        dirCache.clear()
    }

    fun sendBytes(raw: String) {
        val h = handle ?: return
        if (raw.isEmpty()) return
        val tid = termId
        val b64 = Base64.encodeToString(raw.toByteArray(Charsets.UTF_8), Base64.NO_WRAP)
        scope.launch(Dispatchers.IO) {
            h.session.sendTerm(JSONObject().put("op", "input").put("termId", tid).put("data", b64))
        }
    }

    fun updateSize(cols: Int, rows: Int) {
        val tc = cols.coerceIn(32, 240)
        val tr = rows.coerceIn(8, 100)
        if (tc == termCols && tr == termRows && lastSentSize == (tc to tr)) return
        termCols = tc
        termRows = tr
        vt.resize(tc, tr)
        vtRev++
        val h = handle ?: return
        if (status != "open") return
        val targetSize = tc to tr
        if (lastSentSize == targetSize) return
        resizeJob?.cancel()
        val tid = termId
        resizeJob = scope.launch {
            delay(120L)
            if (handle !== h || status != "open") return@launch
            lastSentSize = targetSize
            withContext(Dispatchers.IO) {
                h.session.sendTerm(
                    JSONObject()
                        .put("op", "resize")
                        .put("termId", tid)
                        .put("cols", targetSize.first)
                        .put("rows", targetSize.second),
                )
            }
        }
    }

    suspend fun listRemoteDir(dirPath: String): List<RemoteDirEntry> {
        val h = handle ?: return emptyList()
        if (status != "open") return emptyList()
        val cacheKey = dirPath.lowercase()
        dirCache[cacheKey]?.let { return it }
        return runCatching {
            val resp = h.fsCall(JSONObject().put("op", "list").put("path", dirPath), timeoutMs = 4_000L)
            if (resp.optString("kind") == "listing") {
                val arr = resp.optJSONArray("entries")
                val list = ArrayList<RemoteDirEntry>(arr?.length() ?: 0)
                if (arr != null) {
                    for (i in 0 until arr.length()) {
                        val o = arr.optJSONObject(i) ?: continue
                        list.add(RemoteDirEntry(name = o.optString("name"), isDir = o.optBoolean("isDir")))
                    }
                }
                dirCache[cacheKey] = list
                list
            } else {
                emptyList()
            }
        }.getOrElse { emptyList() }
    }

    private fun closeHandleAsync() {
        val old = handle
        val oldTid = termId
        handle = null
        if (old != null) {
            scope.launch(Dispatchers.IO) {
                runCatching { old.session.sendTerm(JSONObject().put("op", "close").put("termId", oldTid)) }
                old.close()
            }
        }
    }

    private fun startSession() {
        val target = device ?: return
        val isWin = OsKind.of(target.hostOs) == OsKind.WINDOWS
        connectJob?.cancel()
        resizeJob?.cancel()
        closeHandleAsync()
        lastSentSize = null
        status = "connecting"
        shellLabel = ""
        vt = VtScreen(cols = termCols, rows = termRows)
        utf8Decoder.reset()
        vtRev++
        dirCache.clear()
        val tid = termId
        val wantShell = shellPref
        val wantElevated = elevated
        val cwdHint = cwd.ifBlank { initialCwd.orEmpty() }.takeIf { it.isNotBlank() }

        connectJob = scope.launch {
            val res = acquireToolLink(app, target)
            if (res.isFailure) {
                status = "error"
                vt.feed("\u001B[31m${res.exceptionOrNull()?.message ?: "connect failed"}\u001B[0m\r\n")
                vtRev++
                return@launch
            }
            val h = res.getOrThrow()
            handle = h
            launch(start = CoroutineStart.UNDISPATCHED) {
                var sawReconnect = false
                h.session.phase.collect { p ->
                    if (p is RemoteSession.Phase.Reconnecting) {
                        sawReconnect = true
                        return@collect
                    }
                    if (p == RemoteSession.Phase.Live && sawReconnect) {
                        sawReconnect = false
                        termId++
                        startSession()
                        return@collect
                    }
                    val errReason = when (p) {
                        is RemoteSession.Phase.Failed -> Messages.problem(app, p.reason)
                        is RemoteSession.Phase.Ended -> Messages.problem(app, p.reason)
                        is RemoteSession.Phase.WaitingHost -> app.getString(R.string.device_waiting)
                        RemoteSession.Phase.Closed -> "session closed"
                        else -> null
                    }
                    if (errReason != null && status != "error" && status != "exited") {
                        status = "error"
                        vt.feed("\r\n\u001B[31m[$errReason]\u001B[0m\r\n")
                        vtRev++
                    }
                }
            }
            launch(start = CoroutineStart.UNDISPATCHED) {
                h.session.fsEvents.collect { (id, resp) -> h.onFsResp(id, resp) }
            }
            launch(start = CoroutineStart.UNDISPATCHED) {
                h.session.termEvents.collect { ev ->
                    if (ev.optInt("termId", -1) != tid) return@collect
                    when (ev.optString("kind")) {
                        "opened" -> {
                            shellLabel = ev.optString("shell", "")
                            val remoteCwd = ev.optString("cwd", "")
                            if (remoteCwd.isNotBlank()) cwd = remoteCwd
                            status = "open"
                        }
                        "output" -> {
                            if (status == "connecting") status = "open"
                            val b64 = ev.optString("data", "")
                            if (b64.isNotEmpty()) {
                                val raw = utf8Decoder.decode(Base64.decode(b64, Base64.DEFAULT))
                                if (raw.isNotEmpty()) {
                                    val prevAlt = vt.inAltScreen
                                    vt.feed(raw)
                                    // 进入/退出全屏 TUI（codex/claude/vim）时自动切换直输/命令栏模式
                                    if (!prevAlt && vt.inAltScreen) {
                                        directInput = true
                                    } else if (prevAlt && !vt.inAltScreen) {
                                        directInput = false
                                    }
                                    vtRev++
                                    if (minimized) hasUnreadOutput = true
                                }
                            }
                        }
                        "exited" -> {
                            status = "exited"
                            vt.feed("\r\n\u001B[90m[exited]\u001B[0m\r\n")
                            vtRev++
                        }
                        "error" -> {
                            status = "error"
                            vt.feed("\r\n\u001B[31m[error: ${ev.optString("message")}]\u001B[0m\r\n")
                            vtRev++
                        }
                    }
                }
            }

            val resolvedCwdTriple = withContext(Dispatchers.IO) {
                var detectedHome: String? = null
                runCatching {
                    val r = h.fsCall(JSONObject().put("op", "roots"), timeoutMs = 2_500L)
                    if (r.optString("kind") == "roots") {
                        val home = r.optString("home", "")
                        val arr = r.optJSONArray("roots")
                        val parsedRoots = ArrayList<RemoteFsRoot>()
                        if (arr != null) {
                            for (i in 0 until arr.length()) {
                                val o = arr.optJSONObject(i) ?: continue
                                parsedRoots.add(RemoteFsRoot(o.optString("label"), o.optString("path"), o.optString("kind")))
                            }
                        }
                        val lowHome = home.lowercase()
                        val isSysProfile = home.isBlank() ||
                            lowHome.contains("\\systemprofile") ||
                            lowHome.contains("\\localservice") ||
                            lowHome.contains("\\networkservice")
                        if (!isSysProfile) {
                            detectedHome = home
                        } else if (isWin) {
                            val listing = h.fsCall(JSONObject().put("op", "list").put("path", "C:\\Users"), timeoutMs = 2_500L)
                            if (listing.optString("kind") == "listing") {
                                val entriesArr = listing.optJSONArray("entries")
                                val skip = setOf("public", "default", "default user", "all users", "defaultapppool")
                                var bestPath: String? = null
                                var bestMtime = -1L
                                if (entriesArr != null) {
                                    for (i in 0 until entriesArr.length()) {
                                        val e = entriesArr.optJSONObject(i) ?: continue
                                        if (!e.optBoolean("isDir")) continue
                                        val name = e.optString("name")
                                        if (name.lowercase() in skip) continue
                                        val mt = e.optLong("mtime", 0L)
                                        if (bestPath == null || mt > bestMtime) {
                                            bestMtime = mt
                                            bestPath = e.optString("path")
                                        }
                                    }
                                }
                                if (!bestPath.isNullOrBlank()) {
                                    detectedHome = bestPath
                                    parsedRoots.add(0, RemoteFsRoot("Home", bestPath, "shortcut"))
                                }
                            }
                        }
                        withContext(Dispatchers.Main) {
                            quickRoots = parsedRoots
                        }
                    }
                }

                val targetCwd = when {
                    !cwdHint.isNullOrBlank() -> cwdHint
                    !detectedHome.isNullOrBlank() -> detectedHome
                    else -> null
                }
                val openCols = termCols
                val openRows = termRows
                val openCmd = JSONObject()
                    .put("op", "open")
                    .put("termId", tid)
                    .put("cols", openCols)
                    .put("rows", openRows)
                if (!targetCwd.isNullOrBlank()) openCmd.put("cwd", targetCwd)
                if (wantShell.isNotBlank()) openCmd.put("shell", wantShell)
                if (wantElevated) openCmd.put("elevated", true)
                val sent = h.session.sendTerm(openCmd)
                Triple(targetCwd, sent, openCols to openRows)
            }
            val (resolvedCwd, openSent, openedSize) = resolvedCwdTriple
            if (!resolvedCwd.isNullOrBlank() && cwd.isBlank()) {
                cwd = resolvedCwd
            }
            if (!openSent) {
                status = "error"
                vt.feed("\r\n\u001B[31m[error: failed to send terminal open command]\u001B[0m\r\n")
                vtRev++
                return@launch
            }
            lastSentSize = openedSize
            launch {
                delay(12_000L)
                if (status == "connecting") {
                    status = "error"
                    vt.feed("\r\n\u001B[31m[error: terminal open timed out, tap refresh to retry]\u001B[0m\r\n")
                    vtRev++
                }
            }
        }
    }
}

/** 兼容入口：直接委托全局常驻终端管理器打开并在需要时回调清理本地状态 */
@Composable
fun RemoteTerminalDialog(
    device: SavedDevice,
    initialCwd: String? = null,
    onDismiss: () -> Unit,
) {
    val app = AirhandApp.instance
    LaunchedEffect(device.code, initialCwd) {
        app.terminal.open(device, initialCwd)
        onDismiss()
    }
}

/**
 * 全局全屏远端终端覆盖层：支持双输入模式（终端直输 / 底部命令栏）、上下丝滑拖动看 1200 行历史、
 * 选字复制切换、清屏、命令历史面板、管理员终端以及一键挂起后台运行。
 */
@Composable
private fun GlobalLiveTerminalOverlay(mgr: LiveTerminalManager) {
    val device = mgr.device
    if (device == null || mgr.minimized) return

    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val keyboardController = LocalSoftwareKeyboardController.current
    val inputFocusRequester = remember { FocusRequester() }
    val directFocusRequester = remember { FocusRequester() }
    val isWin = OsKind.of(device.hostOs) == OsKind.WINDOWS

    var inputVal by remember { mutableStateOf(TextFieldValue("")) }
    var inputFocused by remember { mutableStateOf(false) }
    var directFieldVal by remember { mutableStateOf(TextFieldValue(DIRECT_SENTINEL, TextRange(DIRECT_SENTINEL.length))) }
    var directFocused by remember { mutableStateOf(false) }
    var selectMode by remember { mutableStateOf(false) }
    var dirPickerOpen by remember { mutableStateOf(false) }
    var dirPickerInput by remember { mutableStateOf("") }
    var historySheetOpen by remember { mutableStateOf(false) }
    var historyCursor by remember { mutableIntStateOf(-1) }
    var remoteEntries by remember { mutableStateOf<List<RemoteDirEntry>>(emptyList()) }

    val scrollState = rememberScrollState()
    val hScrollState = rememberScrollState()
    val showJumpBottom by remember {
        derivedStateOf { scrollState.maxValue > 80 && scrollState.value < scrollState.maxValue - 80 }
    }

    val status = mgr.status
    val vt = mgr.vt
    val vtRev = mgr.vtRev
    val liveAltScreen = remember(vt, vtRev) { vt.inAltScreen }
    val liveOutput = remember(vt, vtRev, mgr.directInput) {
        vt.renderAnnotated(showCursor = mgr.directInput || vt.inAltScreen)
    }
    val liveDotColor = when (status) {
        "open" -> Color(0xFF22C55E)
        "connecting" -> Color(0xFFF59E0B)
        else -> Color(0xFFEF4444)
    }

    // 展开全屏终端时自动将状态栏/导航栏切换为浅色图标（适配深色背景），挂起或关闭时还原
    DisposableEffect(Unit) {
        val window = ctx.findActivity()?.window
        val insetsCtrl = window?.let { WindowCompat.getInsetsController(it, it.decorView) }
        val prevLightStatus = insetsCtrl?.isAppearanceLightStatusBars
        val prevLightNav = insetsCtrl?.isAppearanceLightNavigationBars
        if (insetsCtrl != null) {
            insetsCtrl.isAppearanceLightStatusBars = false
            insetsCtrl.isAppearanceLightNavigationBars = false
        }
        onDispose {
            if (insetsCtrl != null && prevLightStatus != null && prevLightNav != null) {
                insetsCtrl.isAppearanceLightStatusBars = prevLightStatus
                insetsCtrl.isAppearanceLightNavigationBars = prevLightNav
            }
        }
    }

    // 返回键默认挂起终端（保持后台运行），避免误关正在跑的 codex / 脚本
    BackHandler {
        when {
            historySheetOpen -> historySheetOpen = false
            dirPickerOpen -> dirPickerOpen = false
            else -> {
                keyboardController?.hide()
                mgr.suspend()
                Toast.makeText(ctx, "终端已挂起后台运行，点击浮窗可快速恢复", Toast.LENGTH_SHORT).show()
            }
        }
    }

    val pathQuery = remember(inputVal.text, mgr.cwd, isWin) {
        extractRemotePathQuery(inputVal.text, mgr.cwd, isWin)
    }

    LaunchedEffect(pathQuery?.dirPath, status, mgr.directInput) {
        val q = pathQuery
        if (q == null || status != "open" || mgr.directInput) {
            remoteEntries = emptyList()
            return@LaunchedEffect
        }
        delay(150L)
        remoteEntries = mgr.listRemoteDir(q.dirPath)
    }

    val suggestions = remember(inputVal.text, isWin, mgr.history.toList(), pathQuery, remoteEntries) {
        computeTerminalSuggestions(
            input = inputVal.text,
            isWindows = isWin,
            history = mgr.history.toList(),
            pathQuery = pathQuery,
            remoteEntries = remoteEntries,
            limit = 12,
        )
    }

    fun focusInputAndShowKeyboard() {
        runCatching { inputFocusRequester.requestFocus() }
        keyboardController?.show()
    }

    fun focusDirectAndShowKeyboard() {
        directFieldVal = TextFieldValue(DIRECT_SENTINEL, TextRange(DIRECT_SENTINEL.length))
        runCatching { directFocusRequester.requestFocus() }
        keyboardController?.show()
    }

    fun applySuggestion(s: TermSuggestion) {
        val pos = (s.cursorPos ?: s.insertText.length).coerceIn(0, s.insertText.length)
        inputVal = TextFieldValue(s.insertText, selection = TextRange(pos))
        historyCursor = -1
        focusInputAndShowKeyboard()
    }

    fun submitCurrentCommand() {
        val cmd = inputVal.text
        if (status != "open") {
            Toast.makeText(ctx, R.string.terminal_connecting, Toast.LENGTH_SHORT).show()
            return
        }
        mgr.sendBytes("$cmd\r")
        mgr.recordHistory(cmd)
        historyCursor = -1
        inputVal = TextFieldValue("")
    }

    LaunchedEffect(vtRev, liveAltScreen) {
        if (liveAltScreen) {
            scrollState.scrollTo(0)
        } else if (!showJumpBottom) {
            scrollState.scrollTo(scrollState.maxValue)
        }
    }

    Box(
        Modifier
            .fillMaxSize()
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
            ) {},
    ) {
        Surface(
            modifier = Modifier.fillMaxSize(),
            color = TERM_BG,
            contentColor = TERM_TEXT,
        ) {
            Column(Modifier.fillMaxSize()) {
                // 顶部紧凑双行控制栏
                Column(
                    Modifier
                        .fillMaxWidth()
                        .background(TERM_BAR)
                        .statusBarsPadding(),
                ) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 4.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        // 挂起（后台运行，随时一键恢复）
                        IconButton(
                            onClick = {
                                keyboardController?.hide()
                                mgr.suspend()
                                Toast.makeText(ctx, "终端已挂起后台运行", Toast.LENGTH_SHORT).show()
                            },
                            modifier = Modifier.size(36.dp),
                        ) {
                            Icon(Icons.Outlined.KeyboardArrowDown, "挂起", tint = Color(0xFF93C5FD), modifier = Modifier.size(22.dp))
                        }
                        Box(
                            Modifier
                                .size(8.dp)
                                .clip(CircleShape)
                                .background(liveDotColor),
                        )
                        Spacer(Modifier.width(6.dp))
                        Text(
                            device.title().ifBlank { Code.format(device.code) },
                            color = Color.White,
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            softWrap = false,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Spacer(Modifier.width(4.dp))

                        if (isWin) {
                            Surface(
                                onClick = {
                                    mgr.switchShell(if (mgr.shellPref == "powershell") "cmd" else "powershell")
                                },
                                shape = RoundedCornerShape(7.dp),
                                color = TERM_CARD,
                                border = BorderStroke(1.dp, TERM_BORDER),
                            ) {
                                Text(
                                    if (mgr.shellPref == "powershell") "PS" else "CMD",
                                    color = Color(0xFF93C5FD),
                                    fontFamily = Mono,
                                    fontSize = 10.5.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    maxLines = 1,
                                    softWrap = false,
                                    modifier = Modifier.padding(horizontal = 6.dp, vertical = 4.dp),
                                )
                            }
                            Spacer(Modifier.width(4.dp))
                            // 管理员权限终端开关
                            Surface(
                                onClick = {
                                    mgr.toggleElevated()
                                    Toast.makeText(
                                        ctx,
                                        if (mgr.elevated) "正在切换到管理员终端…" else "正在切换回普通终端…",
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                },
                                shape = RoundedCornerShape(7.dp),
                                color = if (mgr.elevated) Color(0xFF451A03) else TERM_CARD,
                                border = BorderStroke(1.dp, if (mgr.elevated) Color(0xFFF59E0B) else TERM_BORDER),
                            ) {
                                Row(
                                    Modifier.padding(horizontal = 6.dp, vertical = 4.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                                ) {
                                    Icon(
                                        Icons.Outlined.Shield,
                                        contentDescription = null,
                                        tint = if (mgr.elevated) Color(0xFFFBBF24) else TERM_MUTED,
                                        modifier = Modifier.size(12.dp),
                                    )
                                    Text(
                                        "管理",
                                        color = if (mgr.elevated) Color(0xFFFCD34D) else TERM_MUTED,
                                        fontSize = 10.5.sp,
                                        fontWeight = if (mgr.elevated) FontWeight.SemiBold else FontWeight.Normal,
                                        maxLines = 1,
                                        softWrap = false,
                                    )
                                }
                            }
                            Spacer(Modifier.width(4.dp))
                        }

                        // 字号缩放（10px ~ 16px）
                        Surface(
                            onClick = { mgr.fontSizeSp = if (mgr.fontSizeSp >= 16) 10 else mgr.fontSizeSp + 1 },
                            shape = RoundedCornerShape(7.dp),
                            color = TERM_CARD,
                            border = BorderStroke(1.dp, TERM_BORDER),
                        ) {
                            Text(
                                "${mgr.fontSizeSp}px",
                                color = TERM_TEXT,
                                fontFamily = Mono,
                                fontSize = 10.5.sp,
                                maxLines = 1,
                                softWrap = false,
                                modifier = Modifier.padding(horizontal = 6.dp, vertical = 4.dp),
                            )
                        }

                        IconButton(
                            onClick = {
                                val plain = liveOutput.text
                                if (plain.isNotBlank()) {
                                    app.clipboard.write(plain)
                                    Toast.makeText(ctx, R.string.copied, Toast.LENGTH_SHORT).show()
                                }
                            },
                            modifier = Modifier.size(32.dp),
                        ) {
                            Icon(Icons.Outlined.ContentCopy, stringResource(R.string.copy_code), tint = TERM_MUTED, modifier = Modifier.size(16.dp))
                        }
                        IconButton(
                            onClick = { mgr.clearScreen() },
                            modifier = Modifier.size(32.dp),
                        ) {
                            Icon(Icons.Outlined.DeleteOutline, stringResource(R.string.terminal_clear), tint = TERM_MUTED, modifier = Modifier.size(16.dp))
                        }
                        IconButton(
                            onClick = { mgr.restart() },
                            modifier = Modifier.size(32.dp),
                        ) {
                            Icon(Icons.Outlined.Refresh, null, tint = TERM_TEXT, modifier = Modifier.size(16.dp))
                        }
                        // 彻底结束终端进程
                        IconButton(
                            onClick = {
                                keyboardController?.hide()
                                mgr.close()
                            },
                            modifier = Modifier.size(32.dp),
                        ) {
                            Icon(Icons.Outlined.Close, stringResource(R.string.close), tint = Color(0xFFFCA5A5), modifier = Modifier.size(17.dp))
                        }
                    }

                    // 第二行：Shell 标识 + TUI 标记 + 工作目录 + 选字/直输快捷切换
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .background(Color(0xFF11161D))
                            .padding(horizontal = 10.dp, vertical = 5.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Row(
                            Modifier
                                .weight(1f)
                                .clickable {
                                    dirPickerInput = mgr.cwd
                                    dirPickerOpen = true
                                },
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            if (mgr.shellLabel.isNotBlank()) {
                                val isAdminLabel = mgr.elevated || mgr.shellLabel.contains("管理员")
                                Surface(
                                    color = if (isAdminLabel) Color(0xFF451A03) else Color(0xFF1E3A5F),
                                    shape = RoundedCornerShape(5.dp),
                                ) {
                                    Text(
                                        mgr.shellLabel,
                                        color = if (isAdminLabel) Color(0xFFFCD34D) else Color(0xFF93C5FD),
                                        fontSize = 10.sp,
                                        fontFamily = Mono,
                                        maxLines = 1,
                                        softWrap = false,
                                        modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                    )
                                }
                            }
                            if (liveAltScreen) {
                                Surface(
                                    color = Color(0xFF3B0764),
                                    shape = RoundedCornerShape(5.dp),
                                ) {
                                    Text(
                                        "TUI",
                                        color = Color(0xFFD8B4FE),
                                        fontSize = 10.sp,
                                        fontFamily = Mono,
                                        fontWeight = FontWeight.SemiBold,
                                        maxLines = 1,
                                        softWrap = false,
                                        modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                    )
                                }
                            }
                            Text(
                                mgr.cwd.ifBlank { "~" },
                                color = TERM_MUTED,
                                fontSize = 11.sp,
                                fontFamily = Mono,
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                        }

                        // 选字模式开关（默认关闭以保障单指上下丝滑拖动浏览历史）
                        if (!liveAltScreen) {
                            Surface(
                                onClick = { selectMode = !selectMode },
                                shape = RoundedCornerShape(6.dp),
                                color = if (selectMode) Color(0xFF1E3A5F) else TERM_CARD,
                                border = BorderStroke(1.dp, if (selectMode) Color(0xFF3B82F6) else TERM_BORDER),
                            ) {
                                Text(
                                    if (selectMode) "选字中" else "选字",
                                    color = if (selectMode) Color(0xFF93C5FD) else TERM_MUTED,
                                    fontSize = 10.sp,
                                    maxLines = 1,
                                    softWrap = false,
                                    modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                                )
                            }
                        }

                        // 双输入模式一键切换：终端直输 vs 底部命令栏
                        Surface(
                            onClick = {
                                val next = !mgr.directInput
                                mgr.directInput = next
                                if (next) {
                                    selectMode = false
                                    focusDirectAndShowKeyboard()
                                } else {
                                    focusInputAndShowKeyboard()
                                }
                            },
                            shape = RoundedCornerShape(6.dp),
                            color = if (mgr.directInput) Color(0xFF14532D) else TERM_CARD,
                            border = BorderStroke(1.dp, if (mgr.directInput) Color(0xFF22C55E) else TERM_BORDER),
                        ) {
                            Text(
                                if (mgr.directInput) "直输" else "命令栏",
                                color = if (mgr.directInput) Color(0xFF86EFAC) else Color(0xFF93C5FD),
                                fontSize = 10.sp,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                softWrap = false,
                                modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                            )
                        }
                    }
                }

                HorizontalDivider(color = TERM_BORDER, thickness = 1.dp)

                // 终端输出主视口：支持上下拖动查看 1200 行滚动历史 + 点击屏幕直接输入（直输模式）
                BoxWithConstraints(
                    Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .background(TERM_BG),
                ) {
                    val visCols = ((maxWidth.value - 20f) / (mgr.fontSizeSp * 0.62f)).toInt().coerceIn(44, 140)
                    val visRows = ((maxHeight.value - 16f) / (mgr.fontSizeSp + 4.5f)).toInt().coerceIn(10, 60)
                    LaunchedEffect(visCols, visRows, status) {
                        mgr.updateSize(visCols, visRows)
                    }

                    // 直输模式隐藏 IME 捕获输入框：实时把每个键入字符 / 中文上屏 / 退格 / 回车直传 PTY
                    if (mgr.directInput) {
                        BasicTextField(
                            value = directFieldVal,
                            onValueChange = { next ->
                                if (next.composition != null) {
                                    // 中文拼音等组合输入期间保留中间态，等选词上屏后再发送到 PTY
                                    directFieldVal = next
                                    return@BasicTextField
                                }
                                val t = next.text
                                when {
                                    t.isEmpty() -> {
                                        mgr.sendBytes("\u007F")
                                        directFieldVal = TextFieldValue(DIRECT_SENTINEL, TextRange(DIRECT_SENTINEL.length))
                                    }
                                    t == DIRECT_SENTINEL -> {
                                        directFieldVal = TextFieldValue(DIRECT_SENTINEL, TextRange(DIRECT_SENTINEL.length))
                                    }
                                    else -> {
                                        val payload = if (t.startsWith(DIRECT_SENTINEL)) {
                                            t.substring(DIRECT_SENTINEL.length)
                                        } else {
                                            t
                                        }.replace("\n", "\r")
                                        if (payload.isNotEmpty()) {
                                            mgr.sendBytes(payload)
                                        }
                                        directFieldVal = TextFieldValue(DIRECT_SENTINEL, TextRange(DIRECT_SENTINEL.length))
                                    }
                                }
                            },
                            singleLine = true,
                            textStyle = TextStyle(color = Color.Transparent, fontSize = 1.sp),
                            cursorBrush = SolidColor(Color.Transparent),
                            keyboardOptions = KeyboardOptions(
                                capitalization = KeyboardCapitalization.None,
                                autoCorrectEnabled = false,
                                keyboardType = KeyboardType.Text,
                                imeAction = ImeAction.Send,
                            ),
                            keyboardActions = KeyboardActions(
                                onSend = { mgr.sendBytes("\r") },
                                onDone = { mgr.sendBytes("\r") },
                            ),
                            modifier = Modifier
                                .size(1.dp)
                                .focusRequester(directFocusRequester)
                                .onFocusChanged { directFocused = it.isFocused }
                                .onPreviewKeyEvent { ev ->
                                    if (ev.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                                    val seq = when {
                                        ev.isCtrlPressed && ev.key == Key.C -> "\u0003"
                                        ev.isCtrlPressed && ev.key == Key.D -> "\u0004"
                                        ev.isCtrlPressed && ev.key == Key.L -> {
                                            mgr.clearScreen()
                                            return@onPreviewKeyEvent true
                                        }
                                        ev.key == Key.Escape -> "\u001B"
                                        ev.key == Key.Tab -> "\t"
                                        ev.key == Key.Enter || ev.key == Key.NumPadEnter -> "\r"
                                        ev.key == Key.Backspace -> "\u007F"
                                        ev.key == Key.DirectionUp -> "\u001B[A"
                                        ev.key == Key.DirectionDown -> "\u001B[B"
                                        ev.key == Key.DirectionLeft -> "\u001B[D"
                                        ev.key == Key.DirectionRight -> "\u001B[C"
                                        else -> null
                                    }
                                    if (seq != null) {
                                        mgr.sendBytes(seq)
                                        true
                                    } else {
                                        false
                                    }
                                },
                        )
                    }

                    val viewportTapModifier = if (mgr.directInput) {
                        Modifier.clickable(
                            interactionSource = remember { MutableInteractionSource() },
                            indication = null,
                        ) { focusDirectAndShowKeyboard() }
                    } else {
                        Modifier
                    }

                    if (liveAltScreen) {
                        Box(
                            Modifier
                                .fillMaxSize()
                                .verticalScroll(scrollState)
                                .horizontalScroll(hScrollState)
                                .then(viewportTapModifier)
                                .padding(horizontal = 10.dp, vertical = 8.dp),
                        ) {
                            Text(
                                text = liveOutput,
                                color = TERM_TEXT,
                                fontFamily = Mono,
                                fontSize = mgr.fontSizeSp.sp,
                                lineHeight = (mgr.fontSizeSp + 4).sp,
                                softWrap = false,
                            )
                        }
                    } else {
                        Box(
                            Modifier
                                .fillMaxSize()
                                .verticalScroll(scrollState)
                                .then(viewportTapModifier)
                                .padding(horizontal = 12.dp, vertical = 10.dp),
                        ) {
                            val bodyContent: @Composable () -> Unit = {
                                if (status == "connecting" && liveOutput.text.isEmpty()) {
                                    Text(
                                        text = stringResource(R.string.terminal_connecting),
                                        color = TERM_MUTED,
                                        fontFamily = Mono,
                                        fontSize = mgr.fontSizeSp.sp,
                                        lineHeight = (mgr.fontSizeSp + 5).sp,
                                    )
                                } else {
                                    Text(
                                        text = liveOutput,
                                        color = TERM_TEXT,
                                        fontFamily = Mono,
                                        fontSize = mgr.fontSizeSp.sp,
                                        lineHeight = (mgr.fontSizeSp + 5).sp,
                                    )
                                }
                            }
                            if (selectMode) {
                                SelectionContainer { bodyContent() }
                            } else {
                                bodyContent()
                            }
                        }
                    }

                    // 底部悬浮快捷按钮（直输唤起键盘 + 回到最新底部）
                    Row(
                        Modifier
                            .align(Alignment.BottomEnd)
                            .padding(10.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (mgr.directInput && !directFocused) {
                            Surface(
                                onClick = { focusDirectAndShowKeyboard() },
                                shape = RoundedCornerShape(999.dp),
                                color = Color(0xFF14532D).copy(alpha = 0.92f),
                                border = BorderStroke(1.dp, Color(0xFF22C55E).copy(alpha = 0.7f)),
                            ) {
                                Row(
                                    Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                                ) {
                                    Icon(Icons.Outlined.Keyboard, null, tint = Color(0xFF86EFAC), modifier = Modifier.size(15.dp))
                                    Text("点击直输", color = Color(0xFF86EFAC), fontSize = 11.sp, maxLines = 1, softWrap = false)
                                }
                            }
                        }
                        if (!liveAltScreen && showJumpBottom) {
                            Surface(
                                onClick = { scope.launch { scrollState.animateScrollTo(scrollState.maxValue) } },
                                shape = RoundedCornerShape(999.dp),
                                color = TERM_CARD.copy(alpha = 0.94f),
                                border = BorderStroke(1.dp, TERM_BORDER),
                            ) {
                                Row(
                                    Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                                ) {
                                    Icon(Icons.Outlined.KeyboardArrowDown, null, tint = Color(0xFF93C5FD), modifier = Modifier.size(16.dp))
                                    Text("底部", color = TERM_TEXT, fontSize = 11.sp, maxLines = 1, softWrap = false)
                                }
                            }
                        }
                    }
                }

                HorizontalDivider(color = TERM_BORDER, thickness = 1.dp)

                // 底部功能区：直输模式下收敛为超紧凑单行快捷键条（为 TUI 腾出约 95dp 纵向视口），命令栏模式展示完整补全与输入框
                Column(
                    Modifier
                        .fillMaxWidth()
                        .background(TERM_BAR)
                        .navigationBarsPadding()
                        .imePadding(),
                ) {
                    if (mgr.directInput) {
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .background(TERM_BAR)
                                .padding(horizontal = 8.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Row(
                                Modifier
                                    .weight(1f)
                                    .horizontalScroll(rememberScrollState()),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                TermQuickKeyChip("命令栏", accent = true) {
                                    mgr.directInput = false
                                    focusInputAndShowKeyboard()
                                }
                                TermQuickKeyChip("Esc") { mgr.sendBytes("\u001B") }
                                TermQuickKeyChip("Tab") { mgr.sendBytes("\t") }
                                TermQuickKeyChip("Ctrl+C", danger = true) { mgr.sendBytes("\u0003") }
                                TermQuickKeyChip("↑") { mgr.sendBytes("\u001B[A") }
                                TermQuickKeyChip("↓") { mgr.sendBytes("\u001B[B") }
                                TermQuickKeyChip("←") { mgr.sendBytes("\u001B[D") }
                                TermQuickKeyChip("→") { mgr.sendBytes("\u001B[C") }
                                TermQuickKeyChip("↵") { mgr.sendBytes("\r") }
                                TermQuickKeyChip("历史") { historySheetOpen = true }
                                TermQuickKeyChip("清屏") { mgr.clearScreen() }
                                TermQuickKeyChip("Ctrl+D") { mgr.sendBytes("\u0004") }
                            }
                            Surface(
                                onClick = { focusDirectAndShowKeyboard() },
                                shape = RoundedCornerShape(8.dp),
                                color = if (directFocused) Color(0xFF14532D) else TERM_CARD,
                                border = BorderStroke(1.dp, if (directFocused) Color(0xFF22C55E) else TERM_BORDER),
                            ) {
                                Box(Modifier.padding(horizontal = 9.dp, vertical = 6.dp), contentAlignment = Alignment.Center) {
                                    Icon(
                                        Icons.Outlined.Keyboard,
                                        contentDescription = "键盘",
                                        tint = if (directFocused) Color(0xFF86EFAC) else TERM_TEXT,
                                        modifier = Modifier.size(16.dp),
                                    )
                                }
                            }
                        }
                    } else {
                        // 智能命令 / 代码 / 远端路径自动补全条
                        LazyRow(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(Color(0xFF11161D))
                                .padding(vertical = 6.dp),
                            contentPadding = PaddingValues(horizontal = 8.dp),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            if (suggestions.isNotEmpty()) {
                                items(suggestions, key = { "${it.kind.name}:${it.insertText}" }) { s ->
                                    val (tagText, tagBg, tagFg) = when (s.kind) {
                                        TermSuggestKind.DIR -> Triple("DIR", Color(0xFF1E3A5F), Color(0xFF93C5FD))
                                        TermSuggestKind.FILE -> Triple("FILE", Color(0xFF164E63), Color(0xFF67E8F9))
                                        TermSuggestKind.HISTORY -> Triple("历史", Color(0xFF451A03), Color(0xFFFCD34D))
                                        TermSuggestKind.FLAG -> Triple("FLAG", Color(0xFF064E3B), Color(0xFF6EE7B7))
                                        TermSuggestKind.SUBCMD -> Triple("子命令", Color(0xFF3B0764), Color(0xFFD8B4FE))
                                        TermSuggestKind.CMD -> Triple("CMD", Color(0xFF1F2937), Color(0xFF9CA3AF))
                                    }
                                    Surface(
                                        onClick = { applySuggestion(s) },
                                        shape = RoundedCornerShape(10.dp),
                                        color = TERM_CARD,
                                        border = BorderStroke(1.dp, TERM_BORDER),
                                    ) {
                                        Row(
                                            Modifier.padding(horizontal = 9.dp, vertical = 6.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        ) {
                                            Surface(color = tagBg, shape = RoundedCornerShape(4.dp)) {
                                                Text(
                                                    tagText,
                                                    color = tagFg,
                                                    fontSize = 9.5.sp,
                                                    fontWeight = FontWeight.SemiBold,
                                                    maxLines = 1,
                                                    softWrap = false,
                                                    modifier = Modifier.padding(horizontal = 4.dp, vertical = 1.dp),
                                                )
                                            }
                                            Text(
                                                s.label,
                                                color = TERM_TEXT,
                                                fontFamily = Mono,
                                                fontSize = 12.sp,
                                                fontWeight = FontWeight.Medium,
                                                maxLines = 1,
                                                softWrap = false,
                                            )
                                            if (s.hint.isNotBlank() && s.kind != TermSuggestKind.HISTORY) {
                                                Text(
                                                    s.hint,
                                                    color = TERM_MUTED,
                                                    fontSize = 10.5.sp,
                                                    maxLines = 1,
                                                    softWrap = false,
                                                )
                                            }
                                        }
                                    }
                                }
                            } else {
                                item {
                                    Surface(
                                        onClick = { mgr.sendBytes("\t") },
                                        shape = RoundedCornerShape(10.dp),
                                        color = TERM_CARD,
                                        border = BorderStroke(1.dp, TERM_BORDER),
                                    ) {
                                        Text(
                                            "按 Tab 发送远端 Shell 补全",
                                            color = TERM_MUTED,
                                            fontSize = 11.sp,
                                            maxLines = 1,
                                            softWrap = false,
                                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                                        )
                                    }
                                }
                            }
                        }

                        // 常用终端快捷键与符号条
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .background(TERM_BAR)
                                .horizontalScroll(rememberScrollState())
                                .padding(horizontal = 8.dp, vertical = 5.dp),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            TermQuickKeyChip(
                                label = "Tab",
                                accent = true,
                                onClick = {
                                    if (inputVal.text.isNotBlank() && suggestions.isNotEmpty()) {
                                        applySuggestion(suggestions.first())
                                    } else {
                                        mgr.sendBytes("\t")
                                    }
                                },
                            )
                            TermQuickKeyChip(
                                label = if (mgr.history.isNotEmpty()) "历史(${mgr.history.size})" else "历史",
                                onClick = { historySheetOpen = true },
                            )
                            if (mgr.history.isNotEmpty()) {
                                TermQuickKeyChip(
                                    label = "上条",
                                    onClick = {
                                        val nextIdx = (historyCursor + 1).coerceAtMost(mgr.history.lastIndex)
                                        historyCursor = nextIdx
                                        val cmd = mgr.history[nextIdx]
                                        inputVal = TextFieldValue(cmd, selection = TextRange(cmd.length))
                                        focusInputAndShowKeyboard()
                                    },
                                )
                            }
                            TermQuickKeyChip("Ctrl+C", danger = true) { mgr.sendBytes("\u0003") }
                            TermQuickKeyChip("↵") { mgr.sendBytes("\r") }
                            TermQuickKeyChip("↑") { mgr.sendBytes("\u001B[A") }
                            TermQuickKeyChip("↓") { mgr.sendBytes("\u001B[B") }
                            TermQuickKeyChip("←") { mgr.sendBytes("\u001B[D") }
                            TermQuickKeyChip("→") { mgr.sendBytes("\u001B[C") }
                            TermQuickKeyChip("Esc") { mgr.sendBytes("\u001B") }

                            val insertSymbols = listOf("/", "\\", "-", "|", "~", "\"", "*")
                            insertSymbols.forEach { sym ->
                                TermQuickKeyChip(sym) {
                                    val t = inputVal.text
                                    val start = inputVal.selection.min.coerceIn(0, t.length)
                                    val end = inputVal.selection.max.coerceIn(0, t.length)
                                    val next = t.substring(0, start) + sym + t.substring(end)
                                    inputVal = TextFieldValue(next, selection = TextRange(start + sym.length))
                                    focusInputAndShowKeyboard()
                                }
                            }
                            TermQuickKeyChip("Ctrl+D") { mgr.sendBytes("\u0004") }
                            TermQuickKeyChip("清屏") { mgr.clearScreen() }
                        }

                        // 底部命令输入胶囊
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .background(TERM_BAR)
                                .padding(start = 10.dp, end = 10.dp, top = 4.dp, bottom = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Row(
                                Modifier
                                    .weight(1f)
                                    .defaultMinSize(minHeight = 46.dp)
                                    .clip(RoundedCornerShape(14.dp))
                                    .background(TERM_BG)
                                    .border(
                                        width = if (inputFocused) 1.5.dp else 1.dp,
                                        color = if (inputFocused) TERM_ACCENT else TERM_BORDER,
                                        shape = RoundedCornerShape(14.dp),
                                    )
                                    .clickable { focusInputAndShowKeyboard() }
                                    .padding(horizontal = 12.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = if (isWin && mgr.shellPref == "powershell") "PS>" else "$",
                                    color = if (mgr.elevated) Color(0xFFFBBF24) else Color(0xFF60A5FA),
                                    fontFamily = Mono,
                                    fontSize = 13.sp,
                                    fontWeight = FontWeight.Bold,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                                Spacer(Modifier.width(8.dp))
                                Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                                    if (inputVal.text.isEmpty()) {
                                        Text(
                                            text = stringResource(R.string.terminal_input_hint),
                                            color = TERM_MUTED,
                                            fontFamily = Mono,
                                            fontSize = 13.sp,
                                            maxLines = 1,
                                            softWrap = false,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                    BasicTextField(
                                        value = inputVal,
                                        onValueChange = {
                                            inputVal = it
                                            historyCursor = -1
                                        },
                                        singleLine = true,
                                        textStyle = TextStyle(
                                            color = Color.White,
                                            fontFamily = Mono,
                                            fontSize = 14.sp,
                                        ),
                                        cursorBrush = SolidColor(Color(0xFF60A5FA)),
                                        keyboardOptions = KeyboardOptions(
                                            capitalization = KeyboardCapitalization.None,
                                            autoCorrectEnabled = false,
                                            keyboardType = KeyboardType.Text,
                                            imeAction = ImeAction.Send,
                                        ),
                                        keyboardActions = KeyboardActions(
                                            onSend = { submitCurrentCommand() },
                                        ),
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .focusRequester(inputFocusRequester)
                                            .onFocusChanged { inputFocused = it.isFocused },
                                    )
                                }
                                if (inputVal.text.isNotEmpty()) {
                                    Icon(
                                        Icons.Outlined.Close,
                                        contentDescription = stringResource(R.string.close),
                                        tint = TERM_MUTED,
                                        modifier = Modifier
                                            .size(20.dp)
                                            .clickable {
                                                inputVal = TextFieldValue("")
                                                historyCursor = -1
                                            },
                                    )
                                }
                            }

                            Surface(
                                onClick = { submitCurrentCommand() },
                                shape = RoundedCornerShape(14.dp),
                                color = if (status == "open") TERM_ACCENT else TERM_CARD,
                                modifier = Modifier.size(46.dp),
                            ) {
                                Box(contentAlignment = Alignment.Center) {
                                    if (status == "connecting") {
                                        CircularProgressIndicator(
                                            color = Color(0xFF93C5FD),
                                            strokeWidth = 2.dp,
                                            modifier = Modifier.size(18.dp),
                                        )
                                    } else {
                                        Icon(
                                            Icons.AutoMirrored.Outlined.Send,
                                            contentDescription = stringResource(R.string.terminal_send),
                                            tint = Color.White,
                                            modifier = Modifier.size(20.dp),
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 工作目录切换对话框
    if (dirPickerOpen) {
        fun jumpToDir(targetPath: String) {
            dirPickerOpen = false
            mgr.changeDir(targetPath)
        }
        AlertDialog(
            onDismissRequest = { dirPickerOpen = false },
            title = { Text("切换工作目录") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (mgr.quickRoots.isNotEmpty()) {
                        LazyRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            items(mgr.quickRoots, key = { "${it.kind}:${it.path}" }) { r ->
                                val label = when {
                                    r.kind == "shortcut" && r.label == "Desktop" -> stringResource(R.string.explorer_root_desktop)
                                    r.kind == "shortcut" && r.label == "Downloads" -> stringResource(R.string.explorer_root_downloads)
                                    r.kind == "shortcut" && r.label == "Documents" -> stringResource(R.string.explorer_root_documents)
                                    r.kind == "shortcut" && r.label == "Home" -> stringResource(R.string.explorer_root_home)
                                    else -> r.label
                                }
                                FilterChip(
                                    selected = mgr.cwd.equals(r.path, ignoreCase = true),
                                    onClick = { jumpToDir(r.path) },
                                    label = { Text(label, maxLines = 1, softWrap = false) },
                                )
                            }
                        }
                    }
                    OutlinedTextField(
                        value = dirPickerInput,
                        onValueChange = { dirPickerInput = it },
                        singleLine = true,
                        label = { Text(stringResource(R.string.explorer_path_hint)) },
                        textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = Mono),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            },
            confirmButton = {
                Button(onClick = { jumpToDir(dirPickerInput) }) {
                    Text(stringResource(R.string.explorer_go))
                }
            },
            dismissButton = {
                TextButton(onClick = { dirPickerOpen = false }) {
                    Text(stringResource(R.string.close))
                }
            },
        )
    }

    // 命令历史浏览与快捷重放对话框
    if (historySheetOpen) {
        AlertDialog(
            onDismissRequest = { historySheetOpen = false },
            title = {
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Icon(Icons.Outlined.History, null, modifier = Modifier.size(20.dp))
                        Text("命令历史 (${mgr.history.size})")
                    }
                    if (mgr.history.isNotEmpty()) {
                        TextButton(onClick = { mgr.history.clear() }) {
                            Text("清空")
                        }
                    }
                }
            },
            text = {
                if (mgr.history.isEmpty()) {
                    Text(
                        "暂无命令历史。通过命令栏发送的命令会自动记录在这里，支持点击回填或一键重放。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    LazyColumn(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(300.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        items(mgr.history.toList(), key = { it }) { cmd ->
                            Surface(
                                onClick = {
                                    historySheetOpen = false
                                    mgr.directInput = false
                                    inputVal = TextFieldValue(cmd, selection = TextRange(cmd.length))
                                    focusInputAndShowKeyboard()
                                },
                                shape = RoundedCornerShape(10.dp),
                                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                                border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f)),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    Modifier.padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    Text(
                                        cmd,
                                        fontFamily = Mono,
                                        fontSize = 12.5.sp,
                                        maxLines = 2,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f),
                                    )
                                    IconButton(
                                        onClick = {
                                            historySheetOpen = false
                                            if (status == "open") {
                                                mgr.sendBytes("$cmd\r")
                                                mgr.recordHistory(cmd)
                                            }
                                        },
                                        modifier = Modifier.size(34.dp),
                                    ) {
                                        Icon(
                                            Icons.Outlined.PlayArrow,
                                            contentDescription = "运行",
                                            tint = MaterialTheme.colorScheme.primary,
                                            modifier = Modifier.size(18.dp),
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { historySheetOpen = false }) {
                    Text(stringResource(R.string.close))
                }
            },
        )
    }
}

/**
 * 全局挂起会话快捷恢复浮窗：
 * - 远控挂起时显示「远控中 · 设备名」胶囊（点击 0ms 瞬时切回画面，× 彻底断开）
 * - 终端挂起时显示「终端 · 设备名」胶囊（带新输出提醒红/蓝点，点击 0ms 瞬时展开，× 结束终端）
 */
@Composable
private fun BoxScopeSuspendedSessionsDock(
    app: AirhandApp,
    inSessionActivity: Boolean,
    modifier: Modifier,
) {
    val ctx = LocalContext.current
    val isDark = LocalAirhandDark.current
    val pillBg = if (isDark) Color(0xFF0F172A).copy(alpha = 0.94f) else MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.96f)
    val sshPillBg = if (isDark) Color(0xFF1A1033).copy(alpha = 0.95f) else MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.96f)
    val termPillBg = if (isDark) Color(0xFF0D1117).copy(alpha = 0.94f) else MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.96f)
    val pillText = if (isDark) Color.White else MaterialTheme.colorScheme.onSurface
    val pillMuted = if (isDark) Color(0xFF94A3B8) else MaterialTheme.colorScheme.onSurfaceVariant
    val allSessions by app.sessions.collectAsState()
    val activeSession by app.session.collectAsState()
    val sessionSuspended by app.sessionSuspended.collectAsState()
    // 主界面展示全部挂起/后台远控会话；在远控界面内仅展示"其他"并发远控会话以便一键切屏
    val desktopPills = if (inSessionActivity) {
        allSessions.filter { it !== activeSession }
    } else {
        allSessions.filter { it !== activeSession || sessionSuspended }
    }
    val showTermPill = app.terminal.isActive && app.terminal.minimized
    val showSshPill = app.ssh.hasActiveTabs && !app.ssh.workspaceOpen
    if (desktopPills.isEmpty() && !showTermPill && !showSshPill) return

    Row(
        modifier = modifier
            .horizontalScroll(rememberScrollState())
            .padding(horizontal = 6.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        desktopPills.forEach { s ->
            val phase by s.phase.collectAsState()
            val hostName by s.hostName.collectAsState()
            val dotColor = when (phase) {
                RemoteSession.Phase.Live -> Color(0xFF22C55E)
                is RemoteSession.Phase.Reconnecting,
                RemoteSession.Phase.Connecting,
                is RemoteSession.Phase.WaitingHost,
                -> Color(0xFFF59E0B)
                else -> Color(0xFFEF4444)
            }
            val title = hostName.ifBlank { Code.format(s.code) }
            Surface(
                onClick = {
                    app.focusSession(s)
                    ctx.startActivity(
                        Intent(ctx, SessionActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
                    )
                },
                shape = RoundedCornerShape(999.dp),
                color = pillBg,
                border = BorderStroke(1.dp, MaterialTheme.colorScheme.primary.copy(alpha = if (isDark) 0.55f else 0.32f)),
                shadowElevation = if (isDark) 6.dp else 3.dp,
            ) {
                Row(
                    Modifier.padding(start = 10.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(Modifier.size(7.dp).clip(CircleShape).background(dotColor))
                    Icon(Icons.Outlined.DesktopWindows, null, tint = if (isDark) Color(0xFF93C5FD) else MaterialTheme.colorScheme.primary, modifier = Modifier.size(15.dp))
                    Text(
                        if (inSessionActivity) title else "远控 · $title",
                        color = pillText,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                    IconButton(
                        onClick = { app.endSession(s) },
                        modifier = Modifier.size(24.dp),
                    ) {
                        Icon(Icons.Outlined.Close, stringResource(R.string.disconnect), tint = pillMuted, modifier = Modifier.size(14.dp))
                    }
                }
            }
        }

        if (showSshPill) {
            val count = app.ssh.tabs.size
            val firstTitle = app.ssh.tabs.firstOrNull { it.id == app.ssh.activeTabId }?.title
                ?: app.ssh.tabs.firstOrNull()?.title
                ?: "SSH"
            Surface(
                onClick = { app.ssh.openWorkspace() },
                shape = RoundedCornerShape(999.dp),
                color = sshPillBg,
                border = BorderStroke(
                    1.dp,
                    if (app.ssh.hasUnread) {
                        if (isDark) Color(0xFFA78BFA) else MaterialTheme.colorScheme.primary
                    } else {
                        if (isDark) Color(0xFF7C3AED).copy(alpha = 0.65f) else MaterialTheme.colorScheme.outline.copy(alpha = 0.35f)
                    },
                ),
                shadowElevation = if (isDark) 6.dp else 3.dp,
            ) {
                Row(
                    Modifier.padding(start = 10.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(Modifier.size(7.dp).clip(CircleShape).background(Color(0xFF22C55E)))
                    Icon(
                        Icons.Outlined.Terminal,
                        null,
                        tint = if (isDark) Color(0xFFC4B5FD) else MaterialTheme.colorScheme.onSecondaryContainer,
                        modifier = Modifier.size(15.dp),
                    )
                    Text(
                        if (count > 1) "SSH($count)" else if (inSessionActivity) "SSH" else "SSH · $firstTitle",
                        color = if (isDark) Color.White else MaterialTheme.colorScheme.onSecondaryContainer,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (app.ssh.hasUnread) {
                        Box(Modifier.size(6.dp).clip(CircleShape).background(Color(0xFF38BDF8)))
                    }
                    IconButton(
                        onClick = { app.ssh.closeAll() },
                        modifier = Modifier.size(24.dp),
                    ) {
                        Icon(Icons.Outlined.Close, stringResource(R.string.close), tint = pillMuted, modifier = Modifier.size(14.dp))
                    }
                }
            }
        }

        if (showTermPill) {
            val dev = app.terminal.device
            val title = dev?.title()?.ifBlank { Code.format(dev.code) } ?: "终端"
            val dotColor = when (app.terminal.status) {
                "open" -> Color(0xFF22C55E)
                "connecting" -> Color(0xFFF59E0B)
                else -> Color(0xFFEF4444)
            }
            Surface(
                onClick = { app.terminal.resume() },
                shape = RoundedCornerShape(999.dp),
                color = termPillBg,
                border = BorderStroke(
                    1.dp,
                    if (app.terminal.hasUnreadOutput) Color(0xFF22C55E).copy(alpha = 0.8f) else MaterialTheme.colorScheme.outlineVariant,
                ),
                shadowElevation = if (isDark) 6.dp else 3.dp,
            ) {
                Row(
                    Modifier.padding(start = 10.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(Modifier.size(7.dp).clip(CircleShape).background(dotColor))
                    Icon(
                        Icons.Outlined.Terminal,
                        null,
                        tint = if (isDark) Color(0xFF86EFAC) else Color(0xFF15803D),
                        modifier = Modifier.size(15.dp),
                    )
                    Text(
                        if (inSessionActivity) "终端" else "终端 · $title",
                        color = pillText,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (app.terminal.hasUnreadOutput) {
                        Box(Modifier.size(6.dp).clip(CircleShape).background(Color(0xFF38BDF8)))
                    }
                    IconButton(
                        onClick = { app.terminal.close() },
                        modifier = Modifier.size(24.dp),
                    ) {
                        Icon(Icons.Outlined.Close, stringResource(R.string.close), tint = pillMuted, modifier = Modifier.size(14.dp))
                    }
                }
            }
        }
    }
}

@Composable
private fun androidx.compose.foundation.layout.BoxScope.SuspendedSessionsDock(
    app: AirhandApp,
    inSessionActivity: Boolean,
) {
    val dockModifier = if (inSessionActivity) {
        Modifier
            .align(Alignment.TopEnd)
            .statusBarsPadding()
            .padding(top = 10.dp, end = 12.dp)
    } else {
        Modifier
            .align(Alignment.BottomCenter)
            .navigationBarsPadding()
            .padding(bottom = 86.dp, start = 12.dp, end = 12.dp)
    }
    BoxScopeSuspendedSessionsDock(
        app = app,
        inSessionActivity = inSessionActivity,
        modifier = dockModifier,
    )
}

@Composable
private fun TermQuickKeyChip(
    label: String,
    accent: Boolean = false,
    danger: Boolean = false,
    onClick: () -> Unit,
) {
    val bg = when {
        accent -> Color(0xFF1E3A5F)
        danger -> Color(0xFF3F1D24)
        else -> TERM_CARD
    }
    val fg = when {
        accent -> Color(0xFF93C5FD)
        danger -> Color(0xFFFCA5A5)
        else -> TERM_TEXT
    }
    val border = when {
        accent -> Color(0xFF2563EB).copy(alpha = 0.6f)
        danger -> Color(0xFFEF4444).copy(alpha = 0.45f)
        else -> TERM_BORDER
    }
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(8.dp),
        color = bg,
        border = BorderStroke(1.dp, border),
    ) {
        Text(
            text = label,
            color = fg,
            fontFamily = Mono,
            fontSize = 12.sp,
            fontWeight = FontWeight.Medium,
            maxLines = 1,
            softWrap = false,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
        )
    }
}
