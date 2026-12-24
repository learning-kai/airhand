package app.airhand.android.ui

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.widget.Toast
import app.airhand.android.AirhandApp
import app.airhand.android.R
import app.airhand.android.core.ClipFiles
import app.airhand.android.core.Code
import app.airhand.android.core.TransferHistory
import app.airhand.android.host.HostService
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * 系统分享菜单里的"发给对方（Airhand）"：
 * - 优先复用当前正在控制的电脑 / 被控端 / ScanDrop 房间；
 * - 若开启了「未远控时后台快捷传文件」且已配对电脑，自动建立轻量加密通道并发送（不抓屏、不醒屏、不锁屏）。
 */
class ShareFilesActivity : Activity() {
    private val ioScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val uris = sharedUris(intent)
        val sharedText = intent.takeIf { it.action == Intent.ACTION_SEND }
            ?.getStringExtra(Intent.EXTRA_TEXT)
            ?.takeIf { it.isNotBlank() }
        val app = application as AirhandApp
        if (!app.account.isAuthenticatedLocal()) {
            Toast.makeText(this, R.string.auth_login_required_toast, Toast.LENGTH_SHORT).show()
            startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP))
            finish()
            return
        }
        // 先定下交给谁：文件描述符交出去一次就不归这里了（见 ClipFiles.offer），不能失败了再换一个
        val session = app.session.value?.takeIf { it.canOfferFiles() }
        if (uris.isEmpty() && sharedText != null) {
            when {
                session != null && !app.scandrop.canSend() -> {
                    session.sendClipboard(sharedText)
                    TransferHistory.record(
                        kind = TransferHistory.Kind.TEXT,
                        outgoing = true,
                        title = getString(R.string.transfer_hist_text),
                        preview = sharedText.replace('\n', ' ').take(120),
                        source = TransferHistory.Source.REMOTE,
                        fullText = sharedText,
                    )
                    Toast.makeText(this, R.string.clipboard_sent, Toast.LENGTH_LONG).show()
                    finish()
                    return
                }
                app.scandrop.canSend() -> {
                    val ok = app.scandrop.sendText(sharedText)
                    Toast.makeText(
                        this,
                        if (ok) R.string.clipboard_sent else R.string.clip_files_no_target,
                        Toast.LENGTH_LONG,
                    ).show()
                    finish()
                    return
                }
                app.backgroundTransfer.canAutoTransfer() -> {
                    val target = app.backgroundTransfer.resolveTarget()
                    if (app.backgroundTransfer.liveSession() == null && target != null) {
                        val label = target.title().ifBlank { Code.format(target.code) }
                        Toast.makeText(this, getString(R.string.quick_transfer_connecting, label), Toast.LENGTH_SHORT).show()
                    }
                    ioScope.launch {
                        app.backgroundTransfer.markActivity()
                        val bg = app.backgroundTransfer.awaitLiveSession(10_000L)
                        val ok = if (bg != null) {
                            bg.sendClipboard(sharedText)
                            TransferHistory.record(
                                kind = TransferHistory.Kind.TEXT,
                                outgoing = true,
                                title = getString(R.string.transfer_hist_text),
                                preview = sharedText.replace('\n', ' ').take(120),
                                source = TransferHistory.Source.REMOTE,
                                fullText = sharedText,
                            )
                            app.backgroundTransfer.markActivity()
                            true
                        } else {
                            false
                        }
                        withContext(Dispatchers.Main) {
                            Toast.makeText(
                                this@ShareFilesActivity,
                                if (ok) R.string.clipboard_sent else R.string.quick_transfer_connect_failed,
                                Toast.LENGTH_LONG,
                            ).show()
                            finish()
                        }
                    }
                    return
                }
                else -> {
                    Toast.makeText(this, R.string.clip_files_no_target, Toast.LENGTH_LONG).show()
                    finish()
                    return
                }
            }
        }
        val send: ((JSONArray) -> Boolean)? = when {
            session != null -> { files -> session.offerFiles(files) }
            HostService.canOfferFiles() -> { files -> HostService.offerFiles(files) }
            else -> null
        }
        if (uris.isNotEmpty() && app.scandrop.canSend()) {
            app.scandrop.sendUris(applicationContext, uris)
            Toast.makeText(this, R.string.drop_sent, Toast.LENGTH_LONG).show()
            finish()
            return
        }
        if (send == null && uris.isNotEmpty() && app.backgroundTransfer.canAutoTransfer()) {
            val target = app.backgroundTransfer.resolveTarget()
            if (app.backgroundTransfer.liveSession() == null && target != null) {
                val label = target.title().ifBlank { Code.format(target.code) }
                Toast.makeText(this, getString(R.string.quick_transfer_connecting, label), Toast.LENGTH_SHORT).show()
            }
            val batchDir = if (uris.size > 1) {
                SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
            } else null
            ioScope.launch {
                app.backgroundTransfer.markActivity()
                val bg = app.backgroundTransfer.awaitLiveSession(10_000L)
                var connectFailed = false
                val ok = if (bg != null) {
                    val sent = ClipFiles.offerAnyDropUris(
                        context = this@ShareFilesActivity,
                        uris = uris,
                        originalQuality = app.settings.value.dropOriginalQuality,
                        autoPaste = false,
                        batchDir = batchDir,
                    ) { files, hint -> bg.offerFiles(files, hint) }
                    app.backgroundTransfer.markActivity()
                    sent
                } else {
                    connectFailed = true
                    false
                }
                withContext(Dispatchers.Main) {
                    val msg = when {
                        ok -> R.string.drop_sent
                        connectFailed -> R.string.quick_transfer_connect_failed
                        else -> R.string.clip_files_no_target
                    }
                    Toast.makeText(this@ShareFilesActivity, msg, Toast.LENGTH_LONG).show()
                    finish()
                }
            }
            return
        }
        val ok = send != null && uris.isNotEmpty() && ClipFiles.offer(this, uris, send)
        Toast.makeText(
            this,
            if (ok) R.string.clip_files_offered else R.string.clip_files_no_target,
            Toast.LENGTH_LONG,
        ).show()
        finish()
    }

    private fun sharedUris(intent: Intent): List<Uri> = when (intent.action) {
        Intent.ACTION_SEND -> listOfNotNull(
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
            } else {
                @Suppress("DEPRECATION")
                intent.getParcelableExtra(Intent.EXTRA_STREAM)
            },
        )
        Intent.ACTION_SEND_MULTIPLE ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
            } else {
                @Suppress("DEPRECATION")
                intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty()
            }
        else -> emptyList()
    }
}
