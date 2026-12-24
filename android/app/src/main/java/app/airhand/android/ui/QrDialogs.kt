package app.airhand.android.ui

import android.content.Intent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import app.airhand.android.AirhandApp
import app.airhand.android.R
import app.airhand.android.core.QrCode

@Composable
fun ScanDropRoomDialog(onDismiss: () -> Unit) {
    val app = AirhandApp.instance
    val room by app.scandrop.state.collectAsState()
    val accountScope = remember { app.account.syncScope }
    var attempt by remember { mutableStateOf(0) }
    var error by remember { mutableStateOf<String?>(null) }

    if (accountScope !== app.account.syncScope) {
        LaunchedEffect(Unit) { onDismiss() }
    } else if (room.qrUrl.isNotBlank()) {
        QrShareDialog(
            title = stringResource(R.string.scandrop_room_qr_title, room.roomId),
            subtitle = stringResource(if (room.accountRoom) R.string.qr_account_room_hint else R.string.scandrop_room_qr_subtitle),
            uri = room.qrUrl,
            onDismiss = onDismiss,
        )
    } else {
        LaunchedEffect(attempt) {
            error = null
            error = app.scandrop.ensureRoomForShare()
        }
        AlertDialog(
            onDismissRequest = onDismiss,
            title = { Text(stringResource(R.string.scandrop_share_room_qr)) },
            text = { Text(error ?: stringResource(R.string.scandrop_room_loading)) },
            confirmButton = {
                if (error != null) {
                    TextButton(onClick = { attempt++ }) { Text(stringResource(R.string.retry)) }
                }
            },
            dismissButton = {
                TextButton(onClick = onDismiss) { Text(stringResource(R.string.close)) }
            },
        )
    }
}

@Composable
internal fun QrPanel(onDismiss: () -> Unit, content: @Composable () -> Unit) {
    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Surface(
            modifier = Modifier.padding(12.dp).widthIn(max = 540.dp).fillMaxWidth(),
            shape = RoundedCornerShape(24.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            content = content,
        )
    }
}

/** 通用二维码展示与分享弹窗（支持中转服务器 / 配对设备 / WebDAV / ScanDrop） */
@Composable
fun QrShareDialog(
    title: String,
    subtitle: String? = null,
    uri: String,
    warning: String? = null,
    onDismiss: () -> Unit,
) {
    val ctx = LocalContext.current
    val bmp = remember(uri) { QrCode.toBitmap(uri, pixelSize = 640) }
    var copied by remember(uri) { mutableStateOf(false) }

    QrPanel(onDismiss) {
        BoxWithConstraints(Modifier.padding(16.dp)) {
            val sideBySide = maxWidth >= 416.dp && maxHeight < 420.dp
            val codeSize = if (sideBySide) minOf(224.dp, maxHeight, maxWidth * 0.45f) else minOf(232.dp, maxWidth)
            val code: @Composable () -> Unit = {
                if (bmp != null) {
                    Image(
                        bitmap = bmp.asImageBitmap(),
                        contentDescription = title,
                        modifier = Modifier.size(codeSize).clip(RoundedCornerShape(14.dp))
                            .background(Color.White).padding(6.dp),
                    )
                } else {
                    Text(stringResource(R.string.qr_unavailable), color = MaterialTheme.colorScheme.error)
                }
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                if (sideBySide) code()
                Column(
                    Modifier.weight(1f).verticalScroll(rememberScrollState()),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    // 邀请链接可能含房间密钥或 WebDAV 密码，仅在主动复制时写入剪贴板。
                    Text(
                        title,
                        style = MaterialTheme.typography.titleLarge,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (!sideBySide) code()
                    if (!warning.isNullOrBlank()) {
                        Text(
                            warning,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.error,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    if (!subtitle.isNullOrBlank()) {
                        Text(
                            subtitle,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                        TextButton(onClick = onDismiss) { Text(stringResource(R.string.close)) }
                        TextButton(
                            enabled = uri.isNotBlank(),
                            onClick = {
                                AirhandApp.instance.clipboard.write(uri)
                                copied = true
                                android.widget.Toast.makeText(ctx, R.string.copied, android.widget.Toast.LENGTH_SHORT).show()
                            },
                        ) {
                            Icon(Icons.Outlined.ContentCopy, null, Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(stringResource(if (copied) R.string.copied else R.string.copy))
                        }
                    }
                }
            }
        }
    }
}

/** 通用配置码 / 二维码导入弹窗（支持粘贴、系统扫码回传，亦支持直接用系统相机扫 airhand:// 唤起） */
@Composable
fun QrImportDialog(
    title: String,
    hint: String,
    placeholder: String,
    onImport: (String) -> String?,
    onDismiss: () -> Unit,
) {
    val ctx = LocalContext.current
    var text by remember { mutableStateOf("") }
    var err by remember { mutableStateOf<String?>(null) }

    val scanLauncher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { res ->
        val raw = res.data?.getStringExtra(QrScannerActivity.EXTRA_QR_RESULT)
            ?: res.data?.getStringExtra("SCAN_RESULT")
            ?: res.data?.getStringExtra("SCAN_RESULT_TEXT")
            ?: res.data?.dataString
        if (!raw.isNullOrBlank()) {
            text = raw
            val problem = onImport(raw)
            if (problem == null) onDismiss() else err = problem
        }
    }

    QrPanel(onDismiss) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(title, style = MaterialTheme.typography.titleLarge)
            OutlinedTextField(
                value = text,
                onValueChange = {
                    text = it
                    err = null
                },
                placeholder = { Text(placeholder) },
                isError = err != null,
                supportingText = err?.let { msg -> { Text(msg) } },
                maxLines = 4,
                modifier = Modifier.fillMaxWidth(),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(
                    onClick = {
                        val clip = AirhandApp.instance.clipboard.read()?.trim().orEmpty()
                        if (clip.isNotEmpty()) {
                            text = clip
                            err = null
                        } else {
                            err = ctx.getString(R.string.problem_no_clipboard_text)
                        }
                    },
                    modifier = Modifier.weight(1f),
                    contentPadding = PaddingValues(horizontal = 4.dp),
                ) {
                    Icon(Icons.Outlined.ContentPaste, null, Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text(stringResource(R.string.qr_paste))
                }
                OutlinedButton(
                    onClick = {
                        scanLauncher.launch(Intent(ctx, QrScannerActivity::class.java))
                    },
                    modifier = Modifier.weight(1f),
                    contentPadding = PaddingValues(horizontal = 4.dp),
                ) {
                    Icon(Icons.Outlined.QrCodeScanner, null, Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text(stringResource(R.string.qr_scan))
                }
            }
            Text(hint, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) }
                TextButton(
                    enabled = text.isNotBlank(),
                    onClick = {
                        val problem = onImport(text.trim())
                        if (problem == null) onDismiss() else err = problem
                    },
                ) {
                    Text(stringResource(R.string.qr_import_confirm))
                }
            }
        }
    }
}
