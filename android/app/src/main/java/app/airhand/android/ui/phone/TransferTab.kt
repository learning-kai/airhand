package app.airhand.android.ui.phone

import android.app.Activity
import android.content.Intent
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.OpenInNew
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.Link
import androidx.compose.material.icons.outlined.PhotoLibrary
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material.icons.outlined.UploadFile
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.airhand.android.AirhandApp
import app.airhand.android.BuildConfig
import app.airhand.android.R
import app.airhand.android.controller.RemoteSession
import app.airhand.android.core.AirhandInvite
import app.airhand.android.core.ClipFiles
import app.airhand.android.core.Code
import app.airhand.android.core.OsKind
import app.airhand.android.core.QrInvite
import app.airhand.android.core.TransferHistory
import app.airhand.android.data.SavedDevice
import app.airhand.android.host.HostState
import app.airhand.android.ui.ChoiceDialog
import app.airhand.android.ui.ContentMaxWidth
import app.airhand.android.ui.Messages
import app.airhand.android.ui.PageHeader
import app.airhand.android.ui.QrImportDialog
import app.airhand.android.ui.QrScannerActivity
import app.airhand.android.ui.QrShareDialog
import app.airhand.android.ui.RemoteExplorerDialog
import app.airhand.android.ui.RemoteTerminalDialog
import app.airhand.android.ui.SettingsGroupCard
import app.airhand.android.ui.theme.Brand
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private enum class HistoryFilter { ALL, INCOMING, OUTGOING }
private enum class TransferChannel { REMOTE, SCANDROP }

/**
 * 独立的「传文件」主页签：
 * * 原生 ScanDrop 扫码快传（扫码直接接入手机端，不再跳转浏览器，并自动写入服务地址）；
 * * 远控直连状态条（有活跃远控会话时一键免配对直传，或按开关使用免远控轻量后台通道）；
 * * 持久化收发记录（支持按全部/已接收/已发送筛选、一键保存/打开文件、复制完整文本、打开下载目录、清理记录）。
 */
@Composable
fun TransferTab(
    modifier: Modifier,
    snackbar: SnackbarHostState,
    onOpenSettings: () -> Unit,
    onScannedInvite: (AirhandInvite) -> String?,
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val settings by app.settings.flow.collectAsState()
    val rawDevices by app.devices.flow.collectAsState()
    val hostState by HostState.flow.collectAsState()
    val selfHostCode = remember(hostState.code) {
        hostState.code?.takeIf { it.length == 6 }
            ?: app.hostCodes.load()?.code?.let { "%06d".format(it) }
    }
    val devices = remember(rawDevices, selfHostCode) {
        if (selfHostCode.isNullOrBlank()) rawDevices else rawDevices.filter { it.code != selfHostCode }
    }
    val dropState by app.scandrop.state.collectAsState()
    val bgState by app.backgroundTransfer.state.collectAsState()
    val session by app.session.collectAsState()
    val phase = session?.phase?.collectAsState()?.value
    val liveSession = session?.takeIf { phase is RemoteSession.Phase.Live }
    val bgTarget = bgState.target ?: app.backgroundTransfer.resolveTarget(settings, devices)
    val bgEnabledAndReady = settings.quickTransferBackground && bgTarget != null
    val history by TransferHistory.items.collectAsState()

    var textDraft by remember { mutableStateOf("") }
    var filter by remember { mutableStateOf(HistoryFilter.ALL) }
    var showRoomQr by remember { mutableStateOf(false) }
    var showPasteDialog by remember { mutableStateOf(false) }
    var showPairModal by remember { mutableStateOf(false) }
    var showBgTargetDialog by remember { mutableStateOf(false) }
    var explorerTarget by remember { mutableStateOf<SavedDevice?>(null) }
    var terminalTarget by remember { mutableStateOf<Pair<SavedDevice, String?>?>(null) }
    var channel by remember(liveSession != null, bgEnabledAndReady, dropState.active) {
        mutableStateOf(
            if (liveSession != null || (bgEnabledAndReady && !dropState.active)) {
                TransferChannel.REMOTE
            } else {
                TransferChannel.SCANDROP
            },
        )
    }
    val activeChannel = if (liveSession == null && !bgEnabledAndReady) TransferChannel.SCANDROP else channel

    val scanLauncher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { res ->
        if (res.resultCode != Activity.RESULT_OK) return@rememberLauncherForActivityResult
        val raw = res.data?.getStringExtra(QrScannerActivity.EXTRA_QR_RESULT)?.trim().orEmpty()
        if (raw.isEmpty()) return@rememberLauncherForActivityResult
        val inv = QrInvite.parse(raw)
        if (inv == null) {
            scope.launch { snackbar.showSnackbar(ctx.getString(R.string.qr_invalid)) }
            return@rememberLauncherForActivityResult
        }
        val err = onScannedInvite(inv)
        if (err != null) {
            scope.launch { snackbar.showSnackbar(err) }
        }
    }

    val pickDropFiles = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        app.scandrop.sendUris(ctx, uris) { sent ->
            scope.launch(Dispatchers.Main) {
                Toast.makeText(ctx, if (sent > 0) R.string.drop_sent else R.string.clip_files_no_target, Toast.LENGTH_SHORT).show()
            }
        }
    }

    val pickDropImages = rememberLauncherForActivityResult(ActivityResultContracts.GetMultipleContents()) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        app.scandrop.sendUris(ctx, uris) { sent ->
            scope.launch(Dispatchers.Main) {
                Toast.makeText(ctx, if (sent > 0) R.string.drop_sent else R.string.clip_files_no_target, Toast.LENGTH_SHORT).show()
            }
        }
    }

    val pickRemoteFiles = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        val active = liveSession
        if (active == null && !app.backgroundTransfer.canAutoTransfer()) return@rememberLauncherForActivityResult
        scope.launch(Dispatchers.IO) {
            var connectFailed = false
            val targetSession = active ?: run {
                if (app.backgroundTransfer.liveSession() == null && bgTarget != null) {
                    val label = bgTarget.title().ifBlank { Code.format(bgTarget.code) }
                    withContext(Dispatchers.Main) {
                        Toast.makeText(ctx, ctx.getString(R.string.quick_transfer_connecting, label), Toast.LENGTH_SHORT).show()
                    }
                }
                app.backgroundTransfer.awaitLiveSession(10_000L).also {
                    if (it == null) connectFailed = true
                }
            }
            val ok = if (targetSession != null) {
                ClipFiles.offerAnyDropUris(
                    context = ctx,
                    uris = uris,
                    originalQuality = settings.dropOriginalQuality,
                    autoPaste = active != null && settings.dropAutoPaste,
                    batchDir = null,
                ) { files, hint -> targetSession.offerFiles(files, hint) }.also {
                    if (active == null) app.backgroundTransfer.markActivity()
                }
            } else {
                false
            }
            withContext(Dispatchers.Main) {
                val msg = when {
                    ok -> R.string.drop_sent
                    connectFailed -> R.string.quick_transfer_connect_failed
                    else -> R.string.clip_files_no_target
                }
                Toast.makeText(ctx, msg, Toast.LENGTH_SHORT).show()
            }
        }
    }

    val pickRemoteImages = rememberLauncherForActivityResult(ActivityResultContracts.GetMultipleContents()) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        val active = liveSession
        if (active == null && !app.backgroundTransfer.canAutoTransfer()) return@rememberLauncherForActivityResult
        scope.launch(Dispatchers.IO) {
            var connectFailed = false
            val targetSession = active ?: run {
                if (app.backgroundTransfer.liveSession() == null && bgTarget != null) {
                    val label = bgTarget.title().ifBlank { Code.format(bgTarget.code) }
                    withContext(Dispatchers.Main) {
                        Toast.makeText(ctx, ctx.getString(R.string.quick_transfer_connecting, label), Toast.LENGTH_SHORT).show()
                    }
                }
                app.backgroundTransfer.awaitLiveSession(10_000L).also {
                    if (it == null) connectFailed = true
                }
            }
            val ok = if (targetSession != null) {
                ClipFiles.offerAnyDropUris(
                    context = ctx,
                    uris = uris,
                    originalQuality = settings.dropOriginalQuality,
                    autoPaste = active != null && settings.dropAutoPaste,
                    batchDir = null,
                ) { files, hint -> targetSession.offerFiles(files, hint) }.also {
                    if (active == null) app.backgroundTransfer.markActivity()
                }
            } else {
                false
            }
            withContext(Dispatchers.Main) {
                val msg = when {
                    ok -> R.string.drop_sent
                    connectFailed -> R.string.quick_transfer_connect_failed
                    else -> R.string.clip_files_no_target
                }
                Toast.makeText(ctx, msg, Toast.LENGTH_SHORT).show()
            }
        }
    }

    val filtered = remember(history, filter) {
        when (filter) {
            HistoryFilter.ALL -> history
            HistoryFilter.INCOMING -> history.filter { !it.outgoing }
            HistoryFilter.OUTGOING -> history.filter { it.outgoing }
        }
    }

    LazyColumn(
        modifier = modifier.fillMaxSize(),
        horizontalAlignment = Alignment.CenterHorizontally,
        contentPadding = PaddingValues(bottom = 28.dp),
    ) {
        // 统一顶栏：右侧独立「扫码配对 / 房间」入口 + 下载目录
        item {
            PageHeader(
                title = stringResource(R.string.tab_transfer),
                actions = {
                    FilledTonalButton(
                        onClick = { showPairModal = true },
                        shape = RoundedCornerShape(11.dp),
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                    ) {
                        Icon(Icons.Outlined.QrCode2, null, Modifier.size(16.dp))
                        Spacer(Modifier.width(5.dp))
                        Text(stringResource(R.string.scandrop_pair_entry), style = MaterialTheme.typography.labelMedium)
                    }
                    Spacer(Modifier.width(4.dp))
                    IconButton(onClick = {
                        if (!ClipFiles.openDownloadsFolder(ctx)) {
                            Toast.makeText(ctx, R.string.transfer_cannot_open, Toast.LENGTH_SHORT).show()
                        }
                    }) {
                        Icon(Icons.Outlined.FolderOpen, stringResource(R.string.transfer_open_downloads))
                    }
                },
            )
        }

        // 模块 1：主传输工作台（支持活跃远控会话、未远控轻量后台通道、与 ScanDrop 房间；配对与二维码归入独立入口）
        item {
            val desktopTarget: SavedDevice? = liveSession?.let { ls ->
                if (ls.os != OsKind.ANDROID && ls.os != OsKind.IOS) {
                    devices.firstOrNull { it.code == ls.code || (ls.hostKey != null && it.hostKey.equals(ls.hostKey, ignoreCase = true)) }
                        ?: SavedDevice(
                            code = ls.code,
                            alias = null,
                            hostName = ls.hostName.value,
                            hostOs = ls.hostOs.value,
                            resume = null,
                            hostKey = ls.hostKey,
                            lastUsed = System.currentTimeMillis(),
                        )
                } else null
            } ?: bgTarget
                ?: devices.firstOrNull { OsKind.of(it.hostOs).let { o -> o != OsKind.ANDROID && o != OsKind.IOS } }

            if (desktopTarget != null) {
                SettingsGroupCard(modifier = Modifier.widthIn(max = ContentMaxWidth)) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clickable { explorerTarget = desktopTarget }
                            .padding(horizontal = 16.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Icon(
                            Icons.Outlined.FolderOpen,
                            null,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(22.dp),
                        )
                        Column(Modifier.weight(1f)) {
                            Text(
                                "${stringResource(R.string.explorer_title)} · ${desktopTarget.title().ifBlank { Code.format(desktopTarget.code) }}",
                                style = MaterialTheme.typography.titleSmall,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                stringResource(R.string.explorer_open_desc),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        IconButton(onClick = { terminalTarget = desktopTarget to null }) {
                            Icon(Icons.Outlined.Terminal, stringResource(R.string.terminal_title))
                        }
                    }
                }
                Spacer(Modifier.height(10.dp))
            }

            val activeRemote = liveSession?.takeIf { activeChannel == TransferChannel.REMOTE }
            val activeBgTarget = bgTarget?.takeIf {
                activeChannel == TransferChannel.REMOTE && activeRemote == null && settings.quickTransferBackground
            }
            val canSend = activeRemote != null || activeBgTarget != null || dropState.wsConnected

            SettingsGroupCard(modifier = Modifier.widthIn(max = ContentMaxWidth)) {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    if (liveSession != null || bgEnabledAndReady) {
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            FilterChip(
                                selected = activeChannel == TransferChannel.REMOTE,
                                onClick = { channel = TransferChannel.REMOTE },
                                label = {
                                    Text(
                                        stringResource(
                                            if (liveSession != null) R.string.drop_channel_remote else R.string.drop_channel_bg_transfer,
                                        ),
                                    )
                                },
                            )
                            FilterChip(
                                selected = activeChannel == TransferChannel.SCANDROP,
                                onClick = { channel = TransferChannel.SCANDROP },
                                label = { Text(stringResource(R.string.drop_channel_scandrop)) },
                            )
                        }
                    }

                    // 单行连接状态栏
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        val dotColor = when {
                            activeRemote != null -> Brand.good
                            activeBgTarget != null && bgState.phase is RemoteSession.Phase.Live -> Brand.good
                            activeBgTarget != null && (bgState.phase is RemoteSession.Phase.Connecting || bgState.phase is RemoteSession.Phase.Reconnecting) ->
                                MaterialTheme.colorScheme.primary
                            activeBgTarget != null -> MaterialTheme.colorScheme.outline
                            dropState.connected -> Brand.good
                            dropState.wsConnected -> MaterialTheme.colorScheme.primary
                            else -> MaterialTheme.colorScheme.outline
                        }
                        Box(Modifier.size(8.dp).clip(CircleShape).background(dotColor))
                        Spacer(Modifier.width(8.dp))
                        if (activeRemote != null) {
                            val hostName by activeRemote.hostName.collectAsState()
                            val label = hostName.ifBlank { Code.format(activeRemote.code) }
                            Text(
                                stringResource(R.string.transfer_remote_ready, label),
                                style = MaterialTheme.typography.bodyMedium,
                                modifier = Modifier.weight(1f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        } else if (activeBgTarget != null) {
                            val targetLabel = activeBgTarget.title().ifBlank { Code.format(activeBgTarget.code) }
                            val bgText = when (bgState.phase) {
                                is RemoteSession.Phase.Live -> stringResource(R.string.quick_transfer_ready, targetLabel)
                                is RemoteSession.Phase.Connecting, is RemoteSession.Phase.Reconnecting ->
                                    stringResource(R.string.quick_transfer_connecting, targetLabel)
                                is RemoteSession.Phase.WaitingHost ->
                                    stringResource(R.string.quick_transfer_waiting_host, targetLabel)
                                else -> stringResource(R.string.quick_transfer_standby, targetLabel)
                            }
                            Text(
                                bgText,
                                style = MaterialTheme.typography.bodyMedium,
                                modifier = Modifier.weight(1f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (bgState.phase !is RemoteSession.Phase.Live) {
                                IconButton(
                                    onClick = { app.backgroundTransfer.warmUp() },
                                    modifier = Modifier.size(32.dp),
                                ) {
                                    Icon(
                                        Icons.Outlined.Refresh,
                                        stringResource(R.string.retry),
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
                        } else if (dropState.active) {
                            val statusText = when {
                                dropState.connected -> stringResource(
                                    R.string.scandrop_status_connected,
                                    dropState.peerName ?: "${dropState.peerCount}",
                                )
                                dropState.wsConnected -> stringResource(R.string.scandrop_status_waiting, dropState.roomId)
                                else -> stringResource(R.string.scandrop_status_connecting)
                            }
                            Text(
                                statusText,
                                style = MaterialTheme.typography.bodyMedium,
                                modifier = Modifier.weight(1f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            TextButton(
                                onClick = { app.scandrop.disconnect() },
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                            ) {
                                Text(stringResource(R.string.scandrop_disconnect), color = MaterialTheme.colorScheme.error)
                            }
                        } else {
                            Text(
                                stringResource(R.string.drop_scandrop_not_connected),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.weight(1f),
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            TextButton(
                                onClick = { showPairModal = true },
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                            ) {
                                Text(stringResource(R.string.scandrop_scan_join))
                            }
                        }
                    }

                    if (activeRemote == null && activeBgTarget == null) {
                        dropState.error?.let { err ->
                            Text(err, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
                        }
                        dropState.busyText?.let { busy ->
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp)
                                Text(busy, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
                            }
                        }
                    }

                    // 统一发送按钮行：发文件 / 发图片 / 发剪贴板（手动发送始终保留，与自动同步开关解耦）
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            onClick = {
                                if (activeRemote != null || activeBgTarget != null) {
                                    if (activeBgTarget != null) app.backgroundTransfer.warmUp()
                                    pickRemoteFiles.launch(arrayOf("*/*"))
                                } else {
                                    pickDropFiles.launch(arrayOf("*/*"))
                                }
                            },
                            enabled = canSend,
                            shape = RoundedCornerShape(12.dp),
                            contentPadding = PaddingValues(horizontal = 10.dp, vertical = 10.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Outlined.UploadFile, null, Modifier.size(17.dp))
                            Spacer(Modifier.width(4.dp))
                            Text(stringResource(R.string.transfer_notif_action_file), maxLines = 1)
                        }
                        FilledTonalButton(
                            onClick = {
                                if (activeRemote != null || activeBgTarget != null) {
                                    if (activeBgTarget != null) app.backgroundTransfer.warmUp()
                                    pickRemoteImages.launch("image/*")
                                } else {
                                    pickDropImages.launch("image/*")
                                }
                            },
                            enabled = canSend,
                            shape = RoundedCornerShape(12.dp),
                            contentPadding = PaddingValues(horizontal = 10.dp, vertical = 10.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Outlined.PhotoLibrary, null, Modifier.size(17.dp))
                            Spacer(Modifier.width(4.dp))
                            Text(stringResource(R.string.transfer_notif_action_image), maxLines = 1)
                        }
                        OutlinedButton(
                            onClick = {
                                val clip = app.clipboard.read()
                                if (clip.isNullOrBlank()) {
                                    Toast.makeText(ctx, R.string.problem_no_clipboard_text, Toast.LENGTH_SHORT).show()
                                } else if (activeRemote != null) {
                                    activeRemote.sendClipboard(clip)
                                    TransferHistory.record(
                                        kind = TransferHistory.Kind.TEXT,
                                        outgoing = true,
                                        title = ctx.getString(R.string.transfer_hist_clipboard),
                                        preview = clip.replace('\n', ' ').take(120),
                                        source = TransferHistory.Source.REMOTE,
                                        fullText = clip,
                                    )
                                    Toast.makeText(ctx, R.string.clipboard_sent, Toast.LENGTH_SHORT).show()
                                } else if (activeBgTarget != null) {
                                    val label = activeBgTarget.title().ifBlank { Code.format(activeBgTarget.code) }
                                    scope.launch(Dispatchers.IO) {
                                        if (app.backgroundTransfer.liveSession() == null) {
                                            withContext(Dispatchers.Main) {
                                                Toast.makeText(ctx, ctx.getString(R.string.quick_transfer_connecting, label), Toast.LENGTH_SHORT).show()
                                            }
                                        }
                                        val bg = app.backgroundTransfer.awaitLiveSession(10_000L)
                                        if (bg != null) {
                                            bg.sendClipboard(clip)
                                            TransferHistory.record(
                                                kind = TransferHistory.Kind.TEXT,
                                                outgoing = true,
                                                title = ctx.getString(R.string.transfer_hist_clipboard),
                                                preview = clip.replace('\n', ' ').take(120),
                                                source = TransferHistory.Source.REMOTE,
                                                fullText = clip,
                                            )
                                            app.backgroundTransfer.markActivity()
                                            withContext(Dispatchers.Main) {
                                                Toast.makeText(ctx, R.string.clipboard_sent, Toast.LENGTH_SHORT).show()
                                            }
                                        } else {
                                            withContext(Dispatchers.Main) {
                                                Toast.makeText(ctx, R.string.quick_transfer_connect_failed, Toast.LENGTH_SHORT).show()
                                            }
                                        }
                                    }
                                } else if (app.scandrop.sendText(clip)) {
                                    Toast.makeText(ctx, R.string.clipboard_sent, Toast.LENGTH_SHORT).show()
                                }
                            },
                            enabled = canSend,
                            shape = RoundedCornerShape(12.dp),
                            contentPadding = PaddingValues(horizontal = 10.dp, vertical = 10.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Outlined.ContentPaste, null, Modifier.size(17.dp))
                            Spacer(Modifier.width(4.dp))
                            Text(stringResource(R.string.transfer_notif_action_clip), maxLines = 1)
                        }
                    }

                    // 统一发送文字 / 链接行
                    if (settings.enableTextLinkSend) {
                        Row(
                            Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            OutlinedTextField(
                                value = textDraft,
                                onValueChange = { textDraft = it },
                                placeholder = { Text(stringResource(R.string.transfer_text_placeholder)) },
                                singleLine = true,
                                enabled = canSend,
                                modifier = Modifier.weight(1f),
                            )
                            Button(
                                enabled = canSend && textDraft.isNotBlank(),
                                onClick = {
                                    if (!app.settings.value.enableTextLinkSend) return@Button
                                    val msg = textDraft.trim()
                                    if (msg.isNotEmpty()) {
                                        if (activeRemote != null) {
                                            activeRemote.sendClipboard(msg)
                                            val isUrl = TransferHistory.isPureUrl(msg)
                                            TransferHistory.record(
                                                kind = TransferHistory.Kind.TEXT,
                                                outgoing = true,
                                                title = ctx.getString(if (isUrl) R.string.transfer_hist_url else R.string.transfer_hist_text),
                                                preview = msg.replace('\n', ' ').take(120),
                                                source = TransferHistory.Source.REMOTE,
                                                fullText = msg,
                                            )
                                            textDraft = ""
                                            Toast.makeText(ctx, R.string.clipboard_sent, Toast.LENGTH_SHORT).show()
                                        } else if (activeBgTarget != null) {
                                            val label = activeBgTarget.title().ifBlank { Code.format(activeBgTarget.code) }
                                            scope.launch(Dispatchers.IO) {
                                                if (app.backgroundTransfer.liveSession() == null) {
                                                    withContext(Dispatchers.Main) {
                                                        Toast.makeText(ctx, ctx.getString(R.string.quick_transfer_connecting, label), Toast.LENGTH_SHORT).show()
                                                    }
                                                }
                                                val bg = app.backgroundTransfer.awaitLiveSession(10_000L)
                                                if (bg != null) {
                                                    bg.sendClipboard(msg)
                                                    val isUrl = TransferHistory.isPureUrl(msg)
                                                    TransferHistory.record(
                                                        kind = TransferHistory.Kind.TEXT,
                                                        outgoing = true,
                                                        title = ctx.getString(if (isUrl) R.string.transfer_hist_url else R.string.transfer_hist_text),
                                                        preview = msg.replace('\n', ' ').take(120),
                                                        source = TransferHistory.Source.REMOTE,
                                                        fullText = msg,
                                                    )
                                                    app.backgroundTransfer.markActivity()
                                                    withContext(Dispatchers.Main) {
                                                        textDraft = ""
                                                        Toast.makeText(ctx, R.string.clipboard_sent, Toast.LENGTH_SHORT).show()
                                                    }
                                                } else {
                                                    withContext(Dispatchers.Main) {
                                                        Toast.makeText(ctx, R.string.quick_transfer_connect_failed, Toast.LENGTH_SHORT).show()
                                                    }
                                                }
                                            }
                                        } else if (app.scandrop.sendText(msg)) {
                                            textDraft = ""
                                            Toast.makeText(ctx, R.string.clipboard_sent, Toast.LENGTH_SHORT).show()
                                        }
                                    }
                                },
                                shape = RoundedCornerShape(12.dp),
                            ) {
                                Text(stringResource(R.string.transfer_send_text))
                            }
                        }
                    }

                    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f))
                    Row(
                        Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(
                            Icons.Outlined.Computer,
                            null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(18.dp),
                        )
                        Column(
                            Modifier
                                .weight(1f)
                                .clickable(enabled = devices.isNotEmpty()) { showBgTargetDialog = true },
                        ) {
                            Text(
                                stringResource(R.string.quick_transfer_bg_title),
                                style = MaterialTheme.typography.bodyMedium,
                            )
                            val targetSummary = when {
                                bgTarget != null -> {
                                    val label = bgTarget.title().ifBlank { Code.format(bgTarget.code) }
                                    if (settings.quickTransferTargetCode.isBlank()) {
                                        "${stringResource(R.string.quick_transfer_target_auto)} · $label"
                                    } else {
                                        "$label (${Code.format(bgTarget.code)})"
                                    }
                                }
                                else -> stringResource(R.string.quick_transfer_target_none)
                            }
                            Text(
                                targetSummary,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Switch(
                            checked = settings.quickTransferBackground,
                            onCheckedChange = { v -> app.updateSettings { it.copy(quickTransferBackground = v) } },
                        )
                    }
                }
            }
        }

        // 模块 2：传输记录标题、筛选与一行一行分组列表
        item {
            Column(
                Modifier
                    .widthIn(max = ContentMaxWidth)
                    .fillMaxWidth()
                    .padding(top = 4.dp),
            ) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(start = 20.dp, end = 12.dp, top = 12.dp, bottom = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        stringResource(R.string.transfer_history_title, history.size),
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.weight(1f),
                    )
                    if (history.isNotEmpty()) {
                        TextButton(
                            onClick = {
                                TransferHistory.clear()
                                Toast.makeText(ctx, R.string.transfer_history_cleared, Toast.LENGTH_SHORT).show()
                            },
                            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                        ) {
                            Text(stringResource(R.string.transfer_history_clear), color = MaterialTheme.colorScheme.error)
                        }
                    }
                }
                Row(
                    Modifier.padding(horizontal = 16.dp, vertical = 2.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    FilterChip(
                        selected = filter == HistoryFilter.ALL,
                        onClick = { filter = HistoryFilter.ALL },
                        label = { Text(stringResource(R.string.transfer_filter_all)) },
                    )
                    FilterChip(
                        selected = filter == HistoryFilter.INCOMING,
                        onClick = { filter = HistoryFilter.INCOMING },
                        label = { Text(stringResource(R.string.transfer_filter_in)) },
                    )
                    FilterChip(
                        selected = filter == HistoryFilter.OUTGOING,
                        onClick = { filter = HistoryFilter.OUTGOING },
                        label = { Text(stringResource(R.string.transfer_filter_out)) },
                    )
                }
            }
        }

        if (filtered.isEmpty()) {
            item {
                SettingsGroupCard(modifier = Modifier.widthIn(max = ContentMaxWidth).padding(top = 6.dp)) {
                    Text(
                        stringResource(R.string.transfer_history_empty),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(18.dp),
                    )
                }
            }
        } else {
            item {
                SettingsGroupCard(modifier = Modifier.widthIn(max = ContentMaxWidth).padding(top = 6.dp)) {
                    filtered.forEachIndexed { idx, rec ->
                        if (idx > 0) {
                            HorizontalDivider(
                                Modifier.padding(start = 56.dp, end = 16.dp),
                                thickness = 0.5.dp,
                                color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
                            )
                        }
                        TransferRecordCard(rec, grouped = true)
                    }
                }
            }
        }
    }

    explorerTarget?.let { d ->
        RemoteExplorerDialog(
            device = d,
            onDismiss = { explorerTarget = null },
            onOpenTerminal = { cwd ->
                explorerTarget = null
                terminalTarget = d to cwd.ifBlank { null }
            },
        )
    }

    terminalTarget?.let { (d, cwd) ->
        RemoteTerminalDialog(
            device = d,
            initialCwd = cwd,
            onDismiss = { terminalTarget = null },
        )
    }

    if (showPairModal) {
        AlertDialog(
            onDismissRequest = { showPairModal = false },
            title = { Text(stringResource(R.string.scandrop_card_title)) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(
                        stringResource(R.string.scandrop_card_idle_desc),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Button(
                        onClick = {
                            showPairModal = false
                            scanLauncher.launch(Intent(ctx, QrScannerActivity::class.java))
                        },
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Icon(Icons.Outlined.QrCodeScanner, null, Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(stringResource(R.string.scandrop_scan_join))
                    }
                    if (dropState.active && dropState.qrUrl.isNotBlank()) {
                        FilledTonalButton(
                            onClick = {
                                showPairModal = false
                                showRoomQr = true
                            },
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Icon(Icons.Outlined.QrCode2, null, Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(stringResource(R.string.scandrop_share_room_qr))
                        }
                    } else if (settings.scandropUrl.isNotBlank()) {
                        FilledTonalButton(
                            onClick = {
                                showPairModal = false
                                val err = app.scandrop.createRoom(settings.scandropUrl)
                                if (err != null) {
                                    scope.launch { snackbar.showSnackbar(err) }
                                } else {
                                    showRoomQr = true
                                }
                            },
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Icon(Icons.Outlined.QrCode2, null, Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(stringResource(R.string.scandrop_create_room))
                        }
                    } else {
                        OutlinedButton(
                            onClick = {
                                showPairModal = false
                                onOpenSettings()
                            },
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(stringResource(R.string.open_settings))
                        }
                    }
                    if (!BuildConfig.LOCK_SERVERS && BuildConfig.AUTH_URL.isBlank()) {
                        OutlinedButton(
                            onClick = {
                                showPairModal = false
                                showPasteDialog = true
                            },
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Icon(Icons.Outlined.Link, null, Modifier.size(17.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(stringResource(R.string.scandrop_paste_link))
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { showPairModal = false }) {
                    Text(stringResource(R.string.close))
                }
            },
        )
    }

    if (showRoomQr && dropState.qrUrl.isNotBlank()) {
        QrShareDialog(
            title = stringResource(R.string.scandrop_room_qr_title, dropState.roomId),
            subtitle = stringResource(R.string.scandrop_room_qr_subtitle),
            uri = dropState.qrUrl,
            onDismiss = { showRoomQr = false },
        )
    }

    if (showPasteDialog && !BuildConfig.LOCK_SERVERS && BuildConfig.AUTH_URL.isBlank()) {
        QrImportDialog(
            title = stringResource(R.string.scandrop_paste_link),
            hint = stringResource(R.string.scandrop_card_idle_desc),
            placeholder = "https://drop.example.com/?room=...#k=...",
            onImport = { raw ->
                val inv = QrInvite.parse(raw) ?: return@QrImportDialog ctx.getString(R.string.qr_invalid)
                onScannedInvite(inv)
            },
            onDismiss = { showPasteDialog = false },
        )
    }

    if (showBgTargetDialog) {
        val options = listOf("") + devices.map { it.code }
        val selected = if (devices.any { it.code == settings.quickTransferTargetCode }) settings.quickTransferTargetCode else ""
        ChoiceDialog(
            title = stringResource(R.string.quick_transfer_target_title),
            options = options,
            selected = selected,
            label = { code ->
                if (code.isEmpty()) {
                    Text(stringResource(R.string.quick_transfer_target_auto))
                } else {
                    val dev = devices.firstOrNull { it.code == code }
                    val name = dev?.title()?.ifBlank { Code.format(code) } ?: Code.format(code)
                    Text("$name (${Code.format(code)})")
                }
            },
            onDismiss = { showBgTargetDialog = false },
            onSelect = { code ->
                showBgTargetDialog = false
                app.updateSettings { it.copy(quickTransferTargetCode = code) }
            },
        )
    }
}

/**
 * 单条可交互传输记录卡片（在主界面「传文件」页与远控悬浮菜单中共用）：
 * * 已保存文件/图片：点击直接打开，支持转发分享；
 * * 远控发来的待保存文件：点击直接拉取保存至 `下载/Airhand` 并打开；
 * * 文本 / 链接：点击复制完整文本，链接支持直接打开。
 */
@Composable
fun TransferRecordCard(rec: TransferHistory.Record, grouped: Boolean = false) {
    val ctx = LocalContext.current
    val app = AirhandApp.instance
    val canSaveOffer = !rec.outgoing && rec.offerKey != null && ClipFiles.hasOffer(rec.offerKey)
    val canOpenFile = rec.savedUri != null
    val isUrl = rec.kind == TransferHistory.Kind.TEXT && TransferHistory.isPureUrl(rec.fullText)

    fun primaryAction() {
        when {
            rec.kind == TransferHistory.Kind.TEXT -> {
                val content = rec.fullText?.takeIf { it.isNotEmpty() } ?: rec.preview
                app.clipboard.write(content)
                Toast.makeText(ctx, R.string.copied, Toast.LENGTH_SHORT).show()
            }
            canOpenFile -> {
                if (!ClipFiles.openUri(ctx, rec.savedUri!!, rec.mimeType)) {
                    Toast.makeText(ctx, R.string.transfer_cannot_open, Toast.LENGTH_SHORT).show()
                }
            }
            canSaveOffer -> {
                ClipFiles.save(ctx, rec.offerKey!!, rec.id, openAfter = true)
            }
            !rec.outgoing && rec.offerKey != null -> {
                Toast.makeText(ctx, R.string.transfer_offer_expired, Toast.LENGTH_SHORT).show()
            }
        }
    }

    val kindIcon = when (rec.kind) {
        TransferHistory.Kind.IMAGE -> Icons.Outlined.Image
        TransferHistory.Kind.FILE -> Icons.Outlined.Description
        TransferHistory.Kind.TEXT -> if (isUrl) Icons.Outlined.Link else Icons.Outlined.ContentCopy
    }
    val dirLabel = stringResource(if (rec.outgoing) R.string.transfer_dir_out else R.string.transfer_dir_in)
    val srcLabel = stringResource(
        if (rec.source == TransferHistory.Source.SCANDROP) R.string.transfer_source_scandrop else R.string.transfer_source_remote,
    )
    val ago = Messages.ago(ctx, rec.timestampMs)
    val metaLine = listOfNotNull(
        "$dirLabel · $srcLabel",
        rec.preview.takeIf { it.isNotBlank() && it != rec.title },
        ago.takeIf { it.isNotBlank() },
    ).joinToString(" · ")

    Surface(
        shape = if (grouped) RoundedCornerShape(0.dp) else RoundedCornerShape(14.dp),
        color = if (grouped) androidx.compose.ui.graphics.Color.Transparent else MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = Modifier
            .fillMaxWidth()
            .then(if (grouped) Modifier else Modifier.clip(RoundedCornerShape(14.dp)))
            .clickable(enabled = !rec.saving) { primaryAction() },
    ) {
        Row(
            Modifier.padding(start = 12.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                Modifier
                    .size(34.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(
                        if (rec.outgoing) MaterialTheme.colorScheme.primaryContainer
                        else MaterialTheme.colorScheme.tertiaryContainer,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    kindIcon,
                    null,
                    tint = if (rec.outgoing) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onTertiaryContainer,
                    modifier = Modifier.size(18.dp),
                )
            }
            Spacer(Modifier.width(10.dp))
            Column(Modifier.weight(1f)) {
                Text(
                    rec.title,
                    style = MaterialTheme.typography.bodyMedium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    metaLine,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            when {
                rec.saving -> {
                    CircularProgressIndicator(Modifier.padding(horizontal = 8.dp).size(18.dp), strokeWidth = 2.dp)
                }
                canSaveOffer -> {
                    TextButton(
                        onClick = { ClipFiles.save(ctx, rec.offerKey!!, rec.id, openAfter = true) },
                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp),
                    ) {
                        Icon(Icons.Outlined.Download, null, Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text(stringResource(R.string.transfer_save_and_open))
                    }
                }
                canOpenFile -> {
                    IconButton(
                        onClick = {
                            if (!ClipFiles.openUri(ctx, rec.savedUri!!, rec.mimeType)) {
                                Toast.makeText(ctx, R.string.transfer_cannot_open, Toast.LENGTH_SHORT).show()
                            }
                        },
                        modifier = Modifier.size(34.dp),
                    ) {
                        Icon(Icons.AutoMirrored.Outlined.OpenInNew, stringResource(R.string.transfer_open), Modifier.size(18.dp))
                    }
                    IconButton(
                        onClick = { ClipFiles.shareUri(ctx, rec.savedUri!!, rec.mimeType) },
                        modifier = Modifier.size(34.dp),
                    ) {
                        Icon(Icons.Outlined.Share, stringResource(R.string.share), Modifier.size(17.dp))
                    }
                }
                rec.kind == TransferHistory.Kind.TEXT -> {
                    if (isUrl) {
                        IconButton(
                            onClick = { ClipFiles.openUrl(ctx, rec.fullText!!) },
                            modifier = Modifier.size(34.dp),
                        ) {
                            Icon(Icons.AutoMirrored.Outlined.OpenInNew, stringResource(R.string.transfer_open_link), Modifier.size(18.dp))
                        }
                    }
                    IconButton(
                        onClick = { primaryAction() },
                        modifier = Modifier.size(34.dp),
                    ) {
                        Icon(Icons.Outlined.ContentCopy, stringResource(R.string.copy), Modifier.size(17.dp))
                    }
                }
            }
            IconButton(
                onClick = { TransferHistory.remove(rec.id) },
                modifier = Modifier.size(32.dp),
            ) {
                Icon(Icons.Outlined.DeleteOutline, stringResource(R.string.delete), Modifier.size(16.dp))
            }
        }
    }
}
