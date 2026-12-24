package app.airhand.android.ui

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import app.airhand.android.AirhandApp
import app.airhand.android.R
import app.airhand.android.controller.RemoteSession
import app.airhand.android.core.ClipFiles
import app.airhand.android.core.Code
import app.airhand.android.core.TransferHistory
import app.airhand.android.host.HostService
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * 通知栏快捷传文件入口（透明无界面中转 Activity）：
 * - 发文件（任意格式）、发图片、发剪贴板文字；
 * - 支持当前远控会话、开启开关后的免远控后台通道、被控端会话与 ScanDrop。
 */
class QuickTransferActivity : ComponentActivity() {
    private val ioScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var pendingClipboard = false

    private val pickFiles = registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        handlePickedUris(uris, isImagePicker = false)
    }

    private val pickImages = registerForActivityResult(ActivityResultContracts.GetMultipleContents()) { uris ->
        handlePickedUris(uris, isImagePicker = true)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val app = AirhandApp.instance
        if (!app.account.isAuthenticatedLocal()) {
            Toast.makeText(this, R.string.auth_login_required_toast, Toast.LENGTH_SHORT).show()
            startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP))
            finish()
            return
        }
        val liveSession = app.session.value?.takeIf { it.phase.value is RemoteSession.Phase.Live }
        val bgAuto = app.backgroundTransfer.canAutoTransfer()
        val hostReady = HostService.canOfferFiles()
        val dropReady = app.scandrop.canSend()

        if (liveSession == null && !bgAuto && !hostReady && !dropReady) {
            Toast.makeText(this, R.string.transfer_no_active_session, Toast.LENGTH_SHORT).show()
            startActivity(
                Intent(this, MainActivity::class.java)
                    .putExtra(MainActivity.EXTRA_TAB, MainActivity.TAB_TRANSFER)
                    .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            )
            finish()
            return
        }

        if (liveSession == null && bgAuto) {
            app.backgroundTransfer.warmUp()
        }

        when (intent?.action) {
            ACTION_PICK_FILES -> pickFiles.launch(arrayOf("*/*"))
            ACTION_PICK_IMAGES -> pickImages.launch("image/*")
            ACTION_SEND_CLIPBOARD -> {
                if (liveSession == null && !bgAuto && !dropReady) {
                    Toast.makeText(this, R.string.transfer_no_active_session, Toast.LENGTH_SHORT).show()
                    finish()
                } else {
                    pendingClipboard = true
                }
            }
            else -> finish()
        }
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus && pendingClipboard) {
            pendingClipboard = false
            val app = AirhandApp.instance
            if (!app.account.isAuthenticatedLocal()) {
                Toast.makeText(this, R.string.auth_login_required_toast, Toast.LENGTH_SHORT).show()
                startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP))
                finish()
                return
            }
            val session = app.session.value?.takeIf { it.phase.value is RemoteSession.Phase.Live }
            val bgAuto = app.backgroundTransfer.canAutoTransfer()
            val dropReady = app.scandrop.canSend()
            val text = app.clipboard.read()
            if (session == null && !bgAuto && !dropReady) {
                Toast.makeText(this, R.string.transfer_no_active_session, Toast.LENGTH_SHORT).show()
                finish()
                return
            }
            if (text.isNullOrEmpty()) {
                Toast.makeText(this, R.string.problem_no_clipboard_text, Toast.LENGTH_SHORT).show()
                finish()
                return
            }
            if (session != null && !dropReady) {
                session.sendClipboard(text)
                TransferHistory.record(
                    kind = TransferHistory.Kind.TEXT,
                    outgoing = true,
                    title = getString(R.string.transfer_hist_clipboard),
                    preview = text.replace('\n', ' ').take(120),
                    source = TransferHistory.Source.REMOTE,
                    fullText = text,
                )
                Toast.makeText(this, R.string.clipboard_sent, Toast.LENGTH_SHORT).show()
                finish()
                return
            }
            if (bgAuto && !dropReady) {
                val target = app.backgroundTransfer.resolveTarget()
                if (app.backgroundTransfer.liveSession() == null && target != null) {
                    val label = target.title().ifBlank { Code.format(target.code) }
                    Toast.makeText(this, getString(R.string.quick_transfer_connecting, label), Toast.LENGTH_SHORT).show()
                }
                ioScope.launch {
                    app.backgroundTransfer.markActivity()
                    val bg = app.backgroundTransfer.awaitLiveSession(10_000L)
                    val ok = if (bg != null) {
                        bg.sendClipboard(text)
                        TransferHistory.record(
                            kind = TransferHistory.Kind.TEXT,
                            outgoing = true,
                            title = getString(R.string.transfer_hist_clipboard),
                            preview = text.replace('\n', ' ').take(120),
                            source = TransferHistory.Source.REMOTE,
                            fullText = text,
                        )
                        app.backgroundTransfer.markActivity()
                        true
                    } else if (dropReady) {
                        app.scandrop.sendText(text)
                    } else {
                        false
                    }
                    withContext(Dispatchers.Main) {
                        Toast.makeText(
                            applicationContext,
                            if (ok) R.string.clipboard_sent else R.string.quick_transfer_connect_failed,
                            Toast.LENGTH_SHORT,
                        ).show()
                        finish()
                    }
                }
                return
            }
            val ok = app.scandrop.sendText(text)
            Toast.makeText(this, if (ok) R.string.clipboard_sent else R.string.clip_files_no_target, Toast.LENGTH_SHORT).show()
            finish()
        }
    }

    private fun handlePickedUris(uris: List<Uri>, isImagePicker: Boolean) {
        if (uris.isEmpty()) {
            finish()
            return
        }
        val app = AirhandApp.instance
        if (!app.account.isAuthenticatedLocal()) {
            Toast.makeText(this, R.string.auth_login_required_toast, Toast.LENGTH_SHORT).show()
            startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP))
            finish()
            return
        }
        val settings = app.settings.value
        val session = app.session.value?.takeIf { it.canOfferFiles() }
        val bgAuto = app.backgroundTransfer.canAutoTransfer()
        val batchDir = if (uris.size > 1) {
            SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
        } else null

        if (app.scandrop.canSend()) {
            app.scandrop.sendUris(applicationContext, uris) { sent ->
                ioScope.launch(Dispatchers.Main) {
                    Toast.makeText(
                        applicationContext,
                        if (sent > 0) R.string.drop_sent else R.string.clip_files_no_target,
                        Toast.LENGTH_SHORT,
                    ).show()
                    finish()
                }
            }
            return
        }

        ioScope.launch {
            var connectFailed = false
            val ok = if (session != null) {
                ClipFiles.offerAnyDropUris(
                    context = applicationContext,
                    uris = uris,
                    originalQuality = if (isImagePicker) settings.dropOriginalQuality else true,
                    autoPaste = settings.dropAutoPaste,
                    batchDir = batchDir,
                ) { files, hint -> session.offerFiles(files, hint) }
            } else if (bgAuto) {
                app.backgroundTransfer.markActivity()
                if (app.backgroundTransfer.liveSession() == null) {
                    val target = app.backgroundTransfer.resolveTarget()
                    if (target != null) {
                        val label = target.title().ifBlank { Code.format(target.code) }
                        withContext(Dispatchers.Main) {
                            Toast.makeText(applicationContext, getString(R.string.quick_transfer_connecting, label), Toast.LENGTH_SHORT).show()
                        }
                    }
                }
                val bg = app.backgroundTransfer.awaitLiveSession(10_000L)
                if (bg != null) {
                    val sent = ClipFiles.offerAnyDropUris(
                        context = applicationContext,
                        uris = uris,
                        originalQuality = if (isImagePicker) settings.dropOriginalQuality else true,
                        autoPaste = false,
                        batchDir = batchDir,
                    ) { files, hint -> bg.offerFiles(files, hint) }
                    app.backgroundTransfer.markActivity()
                    sent
                } else if (HostService.canOfferFiles()) {
                    ClipFiles.offer(applicationContext, uris) { files -> HostService.offerFiles(files) }
                } else {
                    connectFailed = true
                    false
                }
            } else if (HostService.canOfferFiles()) {
                ClipFiles.offer(applicationContext, uris) { files -> HostService.offerFiles(files) }
            } else {
                false
            }
            withContext(Dispatchers.Main) {
                val msg = when {
                    ok -> R.string.drop_sent
                    connectFailed -> R.string.quick_transfer_connect_failed
                    else -> R.string.clip_files_no_target
                }
                Toast.makeText(applicationContext, msg, Toast.LENGTH_SHORT).show()
                finish()
            }
        }
    }

    companion object {
        const val ACTION_PICK_FILES = "app.airhand.android.QUICK_TRANSFER_FILES"
        const val ACTION_PICK_IMAGES = "app.airhand.android.QUICK_TRANSFER_IMAGES"
        const val ACTION_SEND_CLIPBOARD = "app.airhand.android.QUICK_TRANSFER_CLIPBOARD"
    }
}
