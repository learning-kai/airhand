package app.airhand.android.core

import android.app.DownloadManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.util.AtomicFile
import android.util.Log
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.core.app.NotificationCompat
import androidx.core.content.FileProvider
import app.airhand.android.AirhandApp
import app.airhand.android.R
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.OutputStream
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

/**
 * 持久化传输记录（保存于 `filesDir/transfer_history.json`，覆盖 ScanDrop 与远程控制收发记录）：
 * * 支持点击直接打开已保存文件、从远控按需拉取并保存打开、复制完整文本、打开链接、单条删除与一键清理。
 */
object TransferHistory {
    private const val TAG = "TransferHistory"
    private const val FILE_NAME = "transfer_history.json"
    private const val MAX_ITEMS = 80

    enum class Kind { FILE, IMAGE, TEXT }
    enum class Source { REMOTE, SCANDROP }

    data class Record(
        val id: Long,
        val kind: Kind,
        val source: Source = Source.REMOTE,
        val outgoing: Boolean,
        val title: String,
        val preview: String,
        val fullText: String? = null,
        val savedUri: String? = null,
        val mimeType: String? = null,
        val sizeBytes: Long = 0L,
        /** 远控发来的延迟拉取文件 offer key（仅当次会话存活，保存落盘后清零） */
        val offerKey: Long? = null,
        val saving: Boolean = false,
        val timestampMs: Long,
    )

    private val nextId = AtomicLong(1L)
    private val _items = MutableStateFlow<List<Record>>(emptyList())
    val items: StateFlow<List<Record>> = _items.asStateFlow()

    @Volatile
    private var storeFile: File? = null

    @Synchronized
    fun init(context: Context) {
        val f = File(context.applicationContext.filesDir, FILE_NAME)
        storeFile = f
        if (!f.exists()) return
        val loaded = runCatching {
            val raw = String(AtomicFile(f).readFully(), Charsets.UTF_8)
            val arr = JSONArray(raw)
            (0 until arr.length()).mapNotNull { i ->
                runCatching { parseRecord(arr.getJSONObject(i)) }.getOrNull()
            }
        }.getOrDefault(emptyList())
        if (loaded.isNotEmpty()) {
            val maxId = loaded.maxOf { it.id }
            nextId.set(maxOf(nextId.get(), maxId + 1L))
            _items.value = loaded.take(MAX_ITEMS)
        }
    }

    @Synchronized
    fun record(
        kind: Kind,
        outgoing: Boolean,
        title: String,
        preview: String,
        source: Source = Source.REMOTE,
        fullText: String? = null,
        savedUri: String? = null,
        mimeType: String? = null,
        sizeBytes: Long = 0L,
        offerKey: Long? = null,
    ): Long {
        val id = nextId.getAndIncrement()
        val entry = Record(
            id = id,
            kind = kind,
            source = source,
            outgoing = outgoing,
            title = title,
            preview = preview,
            fullText = fullText,
            savedUri = savedUri,
            mimeType = mimeType,
            sizeBytes = sizeBytes,
            offerKey = offerKey,
            saving = false,
            timestampMs = System.currentTimeMillis(),
        )
        _items.value = (listOf(entry) + _items.value).take(MAX_ITEMS)
        persistLocked()
        return id
    }

    @Synchronized
    fun update(id: Long, transform: (Record) -> Record) {
        var changed = false
        val next = _items.value.map { r ->
            if (r.id == id) {
                changed = true
                transform(r)
            } else {
                r
            }
        }
        if (changed) {
            _items.value = next
            persistLocked()
        }
    }

    @Synchronized
    fun findByOfferKey(offerKey: Long): Record? =
        _items.value.firstOrNull { it.offerKey == offerKey }

    @Synchronized
    fun remove(id: Long) {
        _items.value = _items.value.filterNot { it.id == id }
        persistLocked()
    }

    @Synchronized
    fun clear() {
        _items.value = emptyList()
        persistLocked()
    }

    fun isPureUrl(text: String?): Boolean {
        val t = text?.trim().orEmpty()
        return t.isNotEmpty() &&
            !t.contains('\n') &&
            !t.contains('\r') &&
            t.none { it.isWhitespace() } &&
            (t.startsWith("http://", ignoreCase = true) || t.startsWith("https://", ignoreCase = true))
    }

    fun formatSize(bytes: Long): String = when {
        bytes <= 0L -> ""
        bytes < 1024L -> "$bytes B"
        bytes < 1024L * 1024L -> String.format(Locale.US, "%.1f KB", bytes / 1024.0)
        bytes < 1024L * 1024L * 1024L -> String.format(Locale.US, "%.1f MB", bytes / (1024.0 * 1024.0))
        else -> String.format(Locale.US, "%.2f GB", bytes / (1024.0 * 1024.0 * 1024.0))
    }

    private fun persistLocked() {
        val f = storeFile ?: return
        val arr = JSONArray()
        for (r in _items.value) {
            arr.put(
                JSONObject()
                    .put("id", r.id)
                    .put("kind", r.kind.name)
                    .put("source", r.source.name)
                    .put("outgoing", r.outgoing)
                    .put("title", r.title)
                    .put("preview", r.preview)
                    .put("fullText", r.fullText ?: JSONObject.NULL)
                    .put("savedUri", r.savedUri ?: JSONObject.NULL)
                    .put("mimeType", r.mimeType ?: JSONObject.NULL)
                    .put("sizeBytes", r.sizeBytes)
                    .put("timestampMs", r.timestampMs),
            )
        }
        runCatching {
            val af = AtomicFile(f)
            val out = af.startWrite()
            try {
                out.write(arr.toString().toByteArray(Charsets.UTF_8))
                af.finishWrite(out)
            } catch (e: Exception) {
                af.failWrite(out)
                throw e
            }
        }.onFailure { Log.w(TAG, "can't persist transfer history", it) }
    }

    private fun parseRecord(o: JSONObject): Record = Record(
        id = o.getLong("id"),
        kind = runCatching { Kind.valueOf(o.optString("kind", "FILE")) }.getOrDefault(Kind.FILE),
        source = runCatching { Source.valueOf(o.optString("source", "REMOTE")) }.getOrDefault(Source.REMOTE),
        outgoing = o.optBoolean("outgoing", false),
        title = o.optString("title", ""),
        preview = o.optString("preview", ""),
        fullText = o.optStringOrNull("fullText"),
        savedUri = o.optStringOrNull("savedUri"),
        mimeType = o.optStringOrNull("mimeType"),
        sizeBytes = o.optLong("sizeBytes", 0L),
        offerKey = null,
        saving = false,
        timestampMs = o.optLong("timestampMs", 0L),
    )
}

/**
 * 剪贴板里的文件（见 Rust 端的 `airhand_link::files`、`android/native/src/files.rs`）：复制时只发清单，粘贴时才传。
 *
 * * 对方复制的文件（[apply]）：放进手机的剪贴板（content URI，[ClipFilesProvider] 提供：别的应用读的时候才经 Rust
 *   向对方取），写入 [TransferHistory]，同时弹出通知和远控顶栏快捷条，一键"保存并打开"到 `下载/Airhand`；
 * * 手机上的文件：通过远控悬浮菜单、通知栏或系统分享发给对方。
 */
object ClipFiles {
    private const val TAG = "ClipFiles"
    private const val CHANNEL = "clipfiles"
    private const val NOTIFICATION = 7301
    const val ACTION_SAVE = "app.airhand.android.SAVE_CLIP_FILES"
    const val EXTRA_KEY = "key"
    private const val CHUNK = 1 shl 20
    /** 远控传来的单个/批量文件总大小不超过 50 MiB 时自动落盘到 下载/Airhand，避免用户到处找文件 */
    private const val AUTO_SAVE_MAX_BYTES = 50L * 1024 * 1024

    /** 远控画面顶部可一键处理的最新收到文件提示 */
    data class IncomingBanner(
        val recordId: Long,
        val title: String,
        val offerKey: Long?,
        val savedUri: String?,
        val mimeType: String?,
        val timestampMs: Long = System.currentTimeMillis(),
    )

    private val _incomingBanner = MutableStateFlow<IncomingBanner?>(null)
    val incomingBanner: StateFlow<IncomingBanner?> = _incomingBanner.asStateFlow()

    fun dismissIncomingBanner(recordId: Long? = null) {
        val cur = _incomingBanner.value ?: return
        if (recordId == null || cur.recordId == recordId) _incomingBanner.value = null
    }

    fun postIncomingBanner(
        recordId: Long,
        title: String,
        offerKey: Long? = null,
        savedUri: String? = null,
        mimeType: String? = null,
    ) {
        _incomingBanner.value = IncomingBanner(recordId, title, offerKey, savedUri, mimeType)
    }

    /** 一项（[FileEntry] 的 JSON） */
    data class Entry(val path: List<String>, val kind: String, val size: Long, val mtime: Long) {
        val name get() = path.last()

        companion object {
            fun parse(o: JSONObject): Entry {
                val p = o.optJSONArray("path") ?: JSONArray()
                return Entry(
                    (0 until p.length()).map { p.getString(it) },
                    o.optString("kind"),
                    o.optLong("size"),
                    if (o.isNull("mtime")) -1 else o.optLong("mtime", -1),
                )
            }
        }
    }

    /** 对方的公告：key → 那几项（[ClipFilesProvider] 按它回答文件名、大小） */
    private val offers = ConcurrentHashMap<Long, List<Entry>>()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val mainHandler = Handler(Looper.getMainLooper())

    fun entry(key: Long, path: List<String>): Entry? = offers[key]?.find { it.path == path }

    fun hasOffer(key: Long): Boolean = offers.containsKey(key)

    fun authority(context: Context) = "${context.packageName}.clipfiles"

    fun uri(context: Context, key: Long, e: Entry): Uri =
        Uri.Builder().scheme("content").authority(authority(context)).appendPath(key.toString())
            .apply { for (p in e.path) appendPath(p) }.build()

    fun inferMimeType(name: String): String {
        val ext = name.substringAfterLast('.', "").lowercase(Locale.US)
        if (ext.isNotEmpty()) {
            MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)?.let { return it }
        }
        return when (ext) {
            "jpg", "jpeg" -> "image/jpeg"
            "png" -> "image/png"
            "webp" -> "image/webp"
            "gif" -> "image/gif"
            "pdf" -> "application/pdf"
            "txt", "log", "md", "json", "csv" -> "text/plain"
            "mp4", "mkv", "mov" -> "video/*"
            "mp3", "wav", "flac", "m4a" -> "audio/*"
            "apk" -> "application/vnd.android.package-archive"
            "zip" -> "application/zip"
            else -> "application/octet-stream"
        }
    }

    fun isImageFilename(name: String): Boolean {
        val ext = name.substringAfterLast('.', "").lowercase(Locale.US)
        return ext in setOf("jpg", "jpeg", "png", "webp", "heic", "heif", "bmp", "gif")
    }

    /**
     * 对方发来文件清单：
     * * `isDrop == true`（电脑悬浮窗主动拖入）：不受剪贴板开关影响，始终自动下载保存到 `下载/Airhand` 并弹出提示。
     * * `isDrop == false`（对方普通 Ctrl+C 复制）：受 `enableClipboardFileSync` 开关控制；
     *   关闭时直接拦截（作为旧版被控端的接收端兜底，不写剪贴板、不落盘、不弹窗、不发通知，仅应答 `filesReady` 防对端阻塞）。
     */
    fun apply(context: Context, key: Long, items: JSONArray, isDrop: Boolean = false) {
        val allowClipFiles = (context.applicationContext as? AirhandApp)?.settings?.value?.enableClipboardFileSync == true
        if (!isDrop && !allowClipFiles) {
            Native.filesReady(key)
            return
        }
        val entries = (0 until items.length()).map { Entry.parse(items.getJSONObject(it)) }
        offers[key] = entries
        while (offers.size > 8) offers.keys.minOrNull()?.let { offers.remove(it) }
        val files = entries.filter { it.kind == "file" }
        runCatching {
            if (files.isNotEmpty()) {
                val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                val clip = ClipData.newUri(context.contentResolver, files[0].name, uri(context, key, files[0]))
                for (f in files.drop(1)) clip.addItem(ClipData.Item(uri(context, key, f)))
                cm.setPrimaryClip(clip)
            }
        }.onFailure { Log.w(TAG, "can't put the files on the clipboard", it) }
        Native.filesReady(key)
        if (entries.isNotEmpty()) {
            val first = entries.first()
            val title = if (entries.size == 1) first.name else "${first.name} +${entries.size - 1}"
            val totalBytes = entries.sumOf { it.size.coerceAtLeast(0L) }
            val isImg = entries.size == 1 && isImageFilename(first.name)
            val mime = if (entries.size == 1 && first.kind == "file") inferMimeType(first.name) else null
            val preview = buildList {
                if (totalBytes > 0L) add(TransferHistory.formatSize(totalBytes))
                if (entries.size > 1) add(entries.take(3).joinToString("、") { it.name })
            }.joinToString(" · ")
            val recordId = TransferHistory.record(
                kind = if (isImg) TransferHistory.Kind.IMAGE else TransferHistory.Kind.FILE,
                outgoing = false,
                title = title,
                preview = preview.ifBlank { context.getString(R.string.transfer_tap_to_save) },
                source = TransferHistory.Source.REMOTE,
                mimeType = mime,
                sizeBytes = totalBytes,
                offerKey = key,
            )
            postIncomingBanner(recordId = recordId, title = title, offerKey = key, mimeType = mime)
            val shouldAutoSave = isDrop || (entries.all { it.kind == "file" } && totalBytes in 0L..AUTO_SAVE_MAX_BYTES)
            if (shouldAutoSave) {
                save(context, key, recordId = recordId, openAfter = false, autoSave = true)
                return
            }
            mainHandler.post {
                Toast.makeText(
                    context.applicationContext,
                    context.getString(R.string.transfer_received_offer, title),
                    Toast.LENGTH_SHORT,
                ).show()
            }
        }
        notifyOffer(context, key, entries)
    }

    private fun ensureChannel(context: Context): NotificationManager {
        val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL, context.getString(R.string.clip_files_channel), NotificationManager.IMPORTANCE_DEFAULT),
            )
        }
        return nm
    }

    private fun notifyOffer(context: Context, key: Long, entries: List<Entry>) {
        val nm = ensureChannel(context)
        val save = PendingIntent.getBroadcast(
            context,
            key.toInt(),
            Intent(context, SaveReceiver::class.java).setAction(ACTION_SAVE).putExtra(EXTRA_KEY, key),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val names = entries.take(3).joinToString("、") { it.name } + if (entries.size > 3) "…" else ""
        val n = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_airhand)
            .setContentTitle(context.getString(R.string.clip_files_title, entries.size))
            .setContentText(names)
            .setStyle(NotificationCompat.BigTextStyle().bigText(context.getString(R.string.clip_files_text, names)))
            .addAction(0, context.getString(R.string.clip_files_save), save)
            .setAutoCancel(true)
            .build()
        // 没有通知权限（Android 13 起要问）时发不出来：剪贴板里照样有
        runCatching { nm.notify(NOTIFICATION, n) }
    }

    /** 通知已收到并保存到 `下载/Airhand` 的文件（点击通知可直接打开） */
    fun notifySavedFile(context: Context, title: String, uri: Uri?, mime: String?) {
        val nm = ensureChannel(context)
        val openIntent = if (uri != null) {
            Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, mime ?: "*/*")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            }
        } else {
            Intent(DownloadManager.ACTION_VIEW_DOWNLOADS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        val pi = PendingIntent.getActivity(
            context,
            (System.currentTimeMillis() and 0x7fff).toInt(),
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val body = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            context.getString(R.string.clip_files_saved_open)
        } else {
            context.getString(R.string.clip_files_saved_app, legacyDir(context).absolutePath)
        }
        val n = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_airhand)
            .setContentTitle(title)
            .setContentText(body)
            .setContentIntent(pi)
            .setAutoCancel(true)
            .build()
        runCatching { nm.notify(NOTIFICATION, n) }
    }

    /** 把对方的公告 `key` 里的东西都保存到"下载/Airhand"（文件夹里的也是）；保存后更新记录并可选立即打开 */
    fun save(
        context: Context,
        key: Long,
        recordId: Long? = null,
        openAfter: Boolean = false,
        autoSave: Boolean = false,
    ) {
        val entries = offers[key]
        val app = context.applicationContext
        val targetRecordId = recordId ?: TransferHistory.findByOfferKey(key)?.id
        if (entries == null) {
            if (targetRecordId != null) {
                TransferHistory.update(targetRecordId) { it.copy(offerKey = null, saving = false) }
            }
            mainHandler.post {
                Toast.makeText(app, R.string.transfer_offer_expired, Toast.LENGTH_SHORT).show()
            }
            return
        }
        if (targetRecordId != null) {
            TransferHistory.update(targetRecordId) { it.copy(saving = true) }
        }
        scope.launch {
            var failed: String? = null
            var firstSavedUri: Uri? = null
            var firstSavedMime: String? = null
            var savedCount = 0
            for (item in entries) {
                when (item.kind) {
                    "file" -> {
                        val saved = saveFile(app, key, item, item.path)
                        if (saved != null) {
                            savedCount++
                            if (firstSavedUri == null) {
                                firstSavedUri = saved
                                firstSavedMime = inferMimeType(item.name)
                            }
                        } else {
                            failed = item.name
                        }
                    }
                    "dir" -> {
                        val r = runCatching {
                            JSONObject(Native.filesList(key, JSONArray(item.path).toString(), true))
                        }.getOrNull()
                        val list = r?.optJSONArray("entries")
                        if (list == null) {
                            failed = item.name
                            continue
                        }
                        for (i in 0 until list.length()) {
                            val e = Entry.parse(list.getJSONObject(i))
                            if (e.kind != "file") continue
                            val full = item.path + e.path
                            val saved = saveFile(app, key, e.copy(path = full), full)
                            if (saved != null) {
                                savedCount++
                                if (firstSavedUri == null) {
                                    firstSavedUri = saved
                                    firstSavedMime = inferMimeType(e.name)
                                }
                            } else {
                                failed = e.name
                            }
                        }
                    }
                }
            }
            if (targetRecordId != null) {
                TransferHistory.update(targetRecordId) { r ->
                    if (firstSavedUri != null) {
                        r.copy(
                            savedUri = firstSavedUri.toString(),
                            mimeType = firstSavedMime ?: r.mimeType,
                            offerKey = null,
                            saving = false,
                            preview = buildList {
                                if (r.sizeBytes > 0L) add(TransferHistory.formatSize(r.sizeBytes))
                                add(app.getString(R.string.transfer_saved_in_downloads))
                            }.joinToString(" · "),
                        )
                    } else {
                        r.copy(saving = false)
                    }
                }
            }
            if (firstSavedUri != null) {
                if (autoSave && targetRecordId != null) {
                    val firstTitle = entries.firstOrNull()?.name ?: app.getString(R.string.clip_files_saved)
                    val bannerTitle = if (savedCount <= 1) firstTitle else "$firstTitle +${savedCount - 1}"
                    postIncomingBanner(
                        recordId = targetRecordId,
                        title = bannerTitle,
                        offerKey = null,
                        savedUri = firstSavedUri.toString(),
                        mimeType = firstSavedMime,
                    )
                } else {
                    dismissIncomingBanner(targetRecordId)
                }
            }
            if (failed != null) {
                val nm = ensureChannel(app)
                val n = NotificationCompat.Builder(app, CHANNEL)
                    .setSmallIcon(R.drawable.ic_stat_airhand)
                    .setContentTitle(app.getString(R.string.clip_files_failed, failed))
                    .setAutoCancel(true)
                    .build()
                runCatching { nm.notify(NOTIFICATION, n) }
                if (openAfter) {
                    mainHandler.post {
                        Toast.makeText(app, app.getString(R.string.clip_files_failed, failed), Toast.LENGTH_SHORT).show()
                    }
                }
            } else {
                val firstTitle = entries.firstOrNull()?.name ?: app.getString(R.string.clip_files_saved)
                val title = if (savedCount <= 1) firstTitle else "$firstTitle +${savedCount - 1}"
                notifySavedFile(app, title, firstSavedUri, firstSavedMime)
                if (autoSave) {
                    mainHandler.post {
                        Toast.makeText(
                            app,
                            app.getString(R.string.transfer_received_saved, title),
                            Toast.LENGTH_SHORT,
                        ).show()
                    }
                } else if (openAfter && firstSavedUri != null) {
                    mainHandler.post {
                        if (!openUri(app, firstSavedUri.toString(), firstSavedMime)) {
                            Toast.makeText(app, R.string.clip_files_saved, Toast.LENGTH_SHORT).show()
                        }
                    }
                } else if (openAfter) {
                    mainHandler.post {
                        Toast.makeText(app, R.string.clip_files_saved, Toast.LENGTH_SHORT).show()
                    }
                }
            }
        }
    }

    /** 将流写入 `下载/Airhand/<dirs>/<name>` 并返回可打开的 `content://` URI */
    fun saveStreamToDownloads(
        context: Context,
        dirs: List<String>,
        rawName: String,
        mime: String? = null,
        write: (OutputStream) -> Unit,
    ): Uri? {
        val safeName = sanitizeFilename(rawName)
        val resolvedMime = mime?.takeIf { it.isNotBlank() && it != "application/octet-stream" }
            ?: inferMimeType(safeName)
        return runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val rel = (listOf(Environment.DIRECTORY_DOWNLOADS, "Airhand") + dirs).joinToString("/")
                val values = ContentValues().apply {
                    put(MediaStore.MediaColumns.DISPLAY_NAME, safeName)
                    put(MediaStore.MediaColumns.MIME_TYPE, resolvedMime)
                    put(MediaStore.MediaColumns.RELATIVE_PATH, rel)
                    put(MediaStore.MediaColumns.IS_PENDING, 1)
                }
                val resolver = context.contentResolver
                val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                    ?: error("can't create $safeName")
                try {
                    val out = resolver.openOutputStream(uri) ?: error("can't write $safeName")
                    out.use(write)
                    values.clear()
                    values.put(MediaStore.MediaColumns.IS_PENDING, 0)
                    resolver.update(uri, values, null, null)
                    uri
                } catch (e: Exception) {
                    runCatching { resolver.delete(uri, null, null) }
                    throw e
                }
            } else {
                val dir = File(legacyDir(context), dirs.joinToString(File.separator)).apply { mkdirs() }
                val dest = allocateUniqueFile(dir, safeName)
                try {
                    dest.outputStream().use(write)
                    FileProvider.getUriForFile(context, "${context.packageName}.dropprovider", dest)
                } catch (e: Exception) {
                    dest.delete()
                    throw e
                }
            }
        }.onFailure { Log.w(TAG, "saving $safeName failed", it) }.getOrNull()
    }

    fun sanitizeFilename(raw: String): String {
        val last = raw.substringAfterLast('/').substringAfterLast('\\').trim()
        val cleaned = last.map { c ->
            when {
                c in listOf('\u0000', '<', '>', ':', '"', '/', '\\', '|', '?', '*') -> '_'
                c.isISOControl() -> '_'
                else -> c
            }
        }.joinToString("").trim('.', ' ')
        return if (cleaned.isEmpty() || cleaned == "." || cleaned == "..") "file" else cleaned
    }

    private fun allocateUniqueFile(dir: File, name: String): File {
        var f = File(dir, name)
        if (!f.exists()) return f
        val dot = name.lastIndexOf('.')
        val stem = if (dot > 0) name.substring(0, dot) else name
        val ext = if (dot > 0) name.substring(dot) else ""
        for (i in 1..9999) {
            f = File(dir, "$stem ($i)$ext")
            if (!f.exists()) return f
        }
        return File(dir, "${stem}_${System.currentTimeMillis()}$ext")
    }

    /** 一个文件存到"下载/Airhand/对方的路径"。阻塞，返回保存后的 URI */
    private fun saveFile(context: Context, key: Long, e: Entry, path: List<String>): Uri? {
        val dirs = path.dropLast(1)
        return saveStreamToDownloads(context, dirs, e.name, inferMimeType(e.name)) { out ->
            copy(key, path, e, out)
        }
    }

    /** Android 9 及更早存在哪里（应用自己的下载目录，不要存储权限） */
    private fun legacyDir(context: Context) =
        File(context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: context.filesDir, "Airhand")

    /** 打开已保存文件（系统默认应用或应用选择器） */
    fun openUri(context: Context, uriString: String, mimeType: String? = null): Boolean {
        val uri = runCatching { Uri.parse(uriString) }.getOrNull() ?: return false
        val mime = mimeType?.takeIf { it.isNotBlank() } ?: "*/*"
        val view = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, mime)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        if (runCatching { context.startActivity(view) }.isSuccess) return true
        val fallback = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "*/*")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        val chooser = Intent.createChooser(fallback, context.getString(R.string.transfer_open_with))
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return runCatching { context.startActivity(chooser) }.isSuccess
    }

    /** 通过系统分享菜单转发已保存文件 */
    fun shareUri(context: Context, uriString: String, mimeType: String? = null): Boolean {
        val uri = runCatching { Uri.parse(uriString) }.getOrNull() ?: return false
        val send = Intent(Intent.ACTION_SEND).apply {
            type = mimeType?.takeIf { it.isNotBlank() } ?: "*/*"
            putExtra(Intent.EXTRA_STREAM, uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        val chooser = Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return runCatching { context.startActivity(chooser) }.isSuccess
    }

    /** 打开系统“下载”目录查看已接收的文件 */
    fun openDownloadsFolder(context: Context): Boolean {
        val dl = Intent(DownloadManager.ACTION_VIEW_DOWNLOADS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (runCatching { context.startActivity(dl) }.isSuccess) return true
        val docs = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(Uri.parse("content://com.android.externalstorage.documents/document/primary%3ADownload%2FAirhand"), "vnd.android.document/directory")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        return runCatching { context.startActivity(docs) }.isSuccess
    }

    /** 打开文本中的 HTTP(S) 链接 */
    fun openUrl(context: Context, url: String): Boolean {
        if (!TransferHistory.isPureUrl(url)) return false
        val i = Intent(Intent.ACTION_VIEW, Uri.parse(url.trim())).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return runCatching { context.startActivity(i) }.isSuccess
    }

    /** 把对方的文件一块一块取下来写进 out */
    private fun copy(key: Long, path: List<String>, e: Entry, out: OutputStream) {
        val f = Native.filesOpen(key, JSONArray(path).toString(), e.size, e.mtime)
        check(f != 0L) { "the offer is gone" }
        try {
            val buf = ByteArray(CHUNK)
            var offset = 0L
            while (offset < e.size) {
                val n = Native.filesRead(f, offset, buf, buf.size)
                check(n >= 0) { "reading failed ($n)" }
                if (n == 0) break
                out.write(buf, 0, n)
                offset += n
            }
            check(offset == e.size) { "short read" }
        } finally {
            Native.filesClose(f)
        }
    }

    /**
     * 手机上分享给 Airhand 的文件（content URI）：打开、交给 Rust 公告。`send` 把文件列表交给控制端 / 被控端，
     * 返回交出去了没有。不管成不成，列表里的文件描述符都归 `send`（Rust 收下了就由 Rust 关，没交到 Rust 的用
     * [closeFds] 关）：这里不再碰它们，也就不能换一个对象再交一次。打开不了的跳过
     */
    fun offer(context: Context, uris: List<Uri>, send: (JSONArray) -> Boolean): Boolean {
        val files = JSONArray()
        var firstUri: Uri? = null
        var totalSize = 0L
        for (uri in uris) {
            runCatching {
                var name = uri.lastPathSegment ?: "file"
                var size = -1L
                context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
                    if (c.moveToFirst()) {
                        c.getString(0)?.let { name = it }
                        if (!c.isNull(1)) size = c.getLong(1)
                    }
                }
                val pfd = context.contentResolver.openFileDescriptor(uri, "r") ?: return@runCatching
                if (size < 0) size = pfd.statSize
                if (size < 0) {
                    pfd.close()
                    return@runCatching
                }
                if (firstUri == null) firstUri = uri
                totalSize += size
                files.put(JSONObject().put("name", name.replace('/', '_')).put("size", size).put("fd", pfd.detachFd()))
            }.onFailure { Log.w(TAG, "can't open a shared file", it) }
        }
        if (files.length() == 0) return false
        val ok = send(files)
        if (ok) {
            val names = (0 until files.length()).mapNotNull { files.optJSONObject(it)?.optString("name") }
            val first = names.firstOrNull() ?: "file"
            val title = if (names.size <= 1) first else "$first +${names.size - 1}"
            TransferHistory.record(
                kind = if (names.size == 1 && isImageFilename(first)) TransferHistory.Kind.IMAGE else TransferHistory.Kind.FILE,
                outgoing = true,
                title = title,
                preview = buildList {
                    if (totalSize > 0L) add(TransferHistory.formatSize(totalSize))
                    if (names.size > 1) add(names.take(3).joinToString("、"))
                }.joinToString(" · "),
                source = TransferHistory.Source.REMOTE,
                mimeType = inferMimeType(first),
                sizeBytes = totalSize,
            )
        }
        return ok
    }

    /** 关掉没交到 Rust 的文件列表里的文件描述符（见 [offer]） */
    fun closeFds(files: JSONArray) {
        for (i in 0 until files.length()) {
            runCatching { android.os.ParcelFileDescriptor.adoptFd(files.getJSONObject(i).getInt("fd")).close() }
        }
    }

    fun dropCacheDir(context: Context): File = File(context.cacheDir, "airhand_drop").apply { mkdirs() }

    /** 启动时清理超过 24 小时的场景二临时压缩缓存 */
    fun cleanupDropCache(context: Context) {
        scope.launch {
            val cutoff = System.currentTimeMillis() - 24L * 3600L * 1000L
            dropCacheDir(context).listFiles()?.forEach { f ->
                if (f.isFile && f.lastModified() < cutoff) {
                    f.delete()
                }
            }
        }
    }

    private val camFileSeq = java.util.concurrent.atomic.AtomicInteger(0)

    fun newCameraDropFile(context: Context): File {
        val dir = dropCacheDir(context)
        val seq = camFileSeq.incrementAndGet() and 0xffff
        return File(dir, "cam_${System.currentTimeMillis()}_$seq.jpg")
    }

    fun cameraDropUri(context: Context, file: File): Uri =
        FileProvider.getUriForFile(context, "${context.packageName}.dropprovider", file)

    private fun isImageUri(context: Context, uri: Uri, name: String): Boolean {
        val mime = runCatching { context.contentResolver.getType(uri) }.getOrNull().orEmpty()
        if (mime.startsWith("image/", ignoreCase = true)) return true
        return isImageFilename(name)
    }

    /**
     * 全格式直传（图片、文档、压缩包、音视频、APK 等所有格式）：
     * * 非图片或开启原图时：直接传原始文件描述符（不做位图解码，零损耗支持任意格式）；
     * * 图片且关闭原图时：按 EXIF 转正并长边压缩至 2048px JPEG。
     */
    fun offerAnyDropUris(
        context: Context,
        uris: List<Uri>,
        originalQuality: Boolean,
        autoPaste: Boolean,
        batchDir: String?,
        send: (JSONArray, JSONObject) -> Boolean,
    ): Boolean {
        val files = JSONArray()
        val cacheDir = dropCacheDir(context)
        val sentNames = ArrayList<String>()
        var allImages = true
        var totalSize = 0L

        uris.forEachIndexed { idx, uri ->
            runCatching {
                var name = uri.lastPathSegment?.substringAfterLast('/') ?: "file_${idx + 1}"
                var size = -1L
                context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
                    if (c.moveToFirst()) {
                        c.getString(0)?.let { name = it }
                        if (!c.isNull(1)) size = c.getLong(1)
                    }
                }
                val isImg = isImageUri(context, uri, name)
                if (!isImg) allImages = false

                if (!isImg) {
                    val pfd = context.contentResolver.openFileDescriptor(uri, "r") ?: return@runCatching
                    if (size < 0) size = pfd.statSize
                    if (size >= 0) {
                        val safeName = name.replace('/', '_')
                        files.put(JSONObject().put("name", safeName).put("size", size).put("fd", pfd.detachFd()))
                        sentNames.add(safeName)
                        totalSize += size
                        return@runCatching
                    }
                    pfd.close()
                    return@runCatching
                }

                val orientation = context.contentResolver.openInputStream(uri)?.use { ins ->
                    runCatching {
                        android.media.ExifInterface(ins).getAttributeInt(
                            android.media.ExifInterface.TAG_ORIENTATION,
                            android.media.ExifInterface.ORIENTATION_NORMAL,
                        )
                    }.getOrDefault(android.media.ExifInterface.ORIENTATION_NORMAL)
                } ?: android.media.ExifInterface.ORIENTATION_NORMAL

                val needTranscode = !originalQuality || orientation != android.media.ExifInterface.ORIENTATION_NORMAL
                if (!needTranscode) {
                    val pfd = context.contentResolver.openFileDescriptor(uri, "r") ?: return@runCatching
                    if (size < 0) size = pfd.statSize
                    if (size >= 0) {
                        val safeName = name.replace('/', '_')
                        files.put(JSONObject().put("name", safeName).put("size", size).put("fd", pfd.detachFd()))
                        sentNames.add(safeName)
                        totalSize += size
                        return@runCatching
                    }
                    pfd.close()
                }

                val decoded = decodeBitmapSafe(context, uri, if (originalQuality) null else 2048)
                if (decoded == null) {
                    val pfd = context.contentResolver.openFileDescriptor(uri, "r") ?: return@runCatching
                    if (size < 0) size = pfd.statSize
                    if (size >= 0) {
                        val safeName = name.replace('/', '_')
                        files.put(JSONObject().put("name", safeName).put("size", size).put("fd", pfd.detachFd()))
                        sentNames.add(safeName)
                        totalSize += size
                    } else {
                        pfd.close()
                    }
                    return@runCatching
                }
                val rotated = applyExifOrientation(decoded, orientation)
                val finalBmp = if (!originalQuality) scaleLongestEdge(rotated, 2048) else rotated

                val baseName = name.substringBeforeLast('.').ifBlank { "photo_${idx + 1}" }.replace('/', '_')
                val outFile = File(cacheDir, "${baseName}_${System.currentTimeMillis()}_$idx.jpg")
                outFile.outputStream().use { out ->
                    finalBmp.compress(android.graphics.Bitmap.CompressFormat.JPEG, 90, out)
                }
                if (finalBmp !== rotated) finalBmp.recycle()
                if (rotated !== decoded) rotated.recycle()
                decoded.recycle()

                val pfd = android.os.ParcelFileDescriptor.open(outFile, android.os.ParcelFileDescriptor.MODE_READ_ONLY)
                val finalName = "$baseName.jpg"
                files.put(
                    JSONObject()
                        .put("name", finalName)
                        .put("size", outFile.length())
                        .put("fd", pfd.detachFd()),
                )
                sentNames.add(finalName)
                totalSize += outFile.length()
            }.onFailure { Log.w(TAG, "can't prepare drop item", it) }
        }
        if (files.length() == 0) return false
        val hint = JSONObject().put("autoPaste", autoPaste)
        if (!batchDir.isNullOrBlank()) hint.put("batchDir", batchDir)
        val ok = send(files, hint)
        if (!ok) {
            closeFds(files)
        } else if (sentNames.isNotEmpty()) {
            val first = sentNames[0]
            val title = if (sentNames.size == 1) first else "$first +${sentNames.size - 1}"
            TransferHistory.record(
                kind = if (allImages) TransferHistory.Kind.IMAGE else TransferHistory.Kind.FILE,
                outgoing = true,
                title = title,
                preview = buildList {
                    if (totalSize > 0L) add(TransferHistory.formatSize(totalSize))
                    if (sentNames.size > 1) add(sentNames.take(3).joinToString("、"))
                }.joinToString(" · "),
                source = TransferHistory.Source.REMOTE,
                mimeType = inferMimeType(first),
                sizeBytes = totalSize,
            )
        }
        return ok
    }

    fun offerDropUris(
        context: Context,
        uris: List<Uri>,
        originalQuality: Boolean,
        autoPaste: Boolean,
        batchDir: String?,
        send: (JSONArray, JSONObject) -> Boolean,
    ): Boolean = offerAnyDropUris(context, uris, originalQuality, autoPaste, batchDir, send)

    private fun decodeBitmapSafe(context: Context, uri: Uri, maxEdge: Int?): android.graphics.Bitmap? {
        val opts = android.graphics.BitmapFactory.Options()
        if (maxEdge != null) {
            opts.inJustDecodeBounds = true
            context.contentResolver.openInputStream(uri)?.use { ins ->
                android.graphics.BitmapFactory.decodeStream(ins, null, opts)
            }
            var sample = 1
            var w = opts.outWidth
            var h = opts.outHeight
            while (maxOf(w, h) / 2 >= maxEdge) {
                sample *= 2
                w /= 2
                h /= 2
            }
            opts.inJustDecodeBounds = false
            opts.inSampleSize = sample
        }
        return context.contentResolver.openInputStream(uri)?.use { ins ->
            android.graphics.BitmapFactory.decodeStream(ins, null, opts)
        }
    }

    private fun applyExifOrientation(bmp: android.graphics.Bitmap, orientation: Int): android.graphics.Bitmap {
        val m = android.graphics.Matrix()
        when (orientation) {
            android.media.ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> m.setScale(-1f, 1f)
            android.media.ExifInterface.ORIENTATION_ROTATE_180 -> m.setRotate(180f)
            android.media.ExifInterface.ORIENTATION_FLIP_VERTICAL -> m.setScale(1f, -1f)
            android.media.ExifInterface.ORIENTATION_TRANSPOSE -> { m.setRotate(90f); m.postScale(-1f, 1f) }
            android.media.ExifInterface.ORIENTATION_ROTATE_90 -> m.setRotate(90f)
            android.media.ExifInterface.ORIENTATION_TRANSVERSE -> { m.setRotate(270f); m.postScale(-1f, 1f) }
            android.media.ExifInterface.ORIENTATION_ROTATE_270 -> m.setRotate(270f)
            else -> return bmp
        }
        return android.graphics.Bitmap.createBitmap(bmp, 0, 0, bmp.width, bmp.height, m, true)
    }

    private fun scaleLongestEdge(bmp: android.graphics.Bitmap, maxEdge: Int): android.graphics.Bitmap {
        val longest = maxOf(bmp.width, bmp.height)
        if (longest <= maxEdge) return bmp
        val ratio = maxEdge.toFloat() / longest.toFloat()
        val w = (bmp.width * ratio).toInt().coerceAtLeast(1)
        val h = (bmp.height * ratio).toInt().coerceAtLeast(1)
        return android.graphics.Bitmap.createScaledBitmap(bmp, w, h, true)
    }

    /** 通知里的"保存到下载" */
    class SaveReceiver : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == ACTION_SAVE) save(context, intent.getLongExtra(EXTRA_KEY, 0))
        }
    }
}
