package app.airhand.android.ui.phone

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.BatteryAlert
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.Notifications
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.automirrored.outlined.ScreenShare
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material.icons.outlined.TouchApp
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material.icons.automirrored.outlined.VolumeUp
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import app.airhand.android.AirhandApp
import app.airhand.android.BuildConfig
import app.airhand.android.R
import app.airhand.android.core.Code
import app.airhand.android.core.QrInvite
import app.airhand.android.core.ServerState
import app.airhand.android.host.HostService
import app.airhand.android.host.HostState
import app.airhand.android.host.InputService
import app.airhand.android.ui.ConfirmDialog
import app.airhand.android.ui.ContentMaxWidth
import app.airhand.android.ui.QrShareDialog
import app.airhand.android.ui.cardBorder
import app.airhand.android.ui.Messages
import app.airhand.android.ui.PageHeader
import app.airhand.android.ui.SectionTitle
import app.airhand.android.ui.SettingsGroupCard
import app.airhand.android.ui.serverColor
import app.airhand.android.ui.theme.Brand
import app.airhand.android.ui.theme.CodeStyle
import app.airhand.android.ui.theme.Mono
import kotlinx.coroutines.launch

/**
 * "共享本机"页：让别人看 / 操作这台手机。
 *
 * 没开始时：说明 + 一个大按钮"开始共享"（系统会弹出录屏确认）。
 * 共享中：大字显示控制码（复制 / 分享），配对码（第一次连接本机的设备要输入；可以换一个、忘掉配对过的），
 * 谁在看（可以全部断开），更换控制码，停止共享。
 * 下面始终是需要的权限，每一项说明用途、状态和"去开启"。
 */
@Composable
fun ShareTab(modifier: Modifier, snackbar: SnackbarHostState) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val st by HostState.flow.collectAsState()
    var confirmStop by remember { mutableStateOf(false) }
    var confirmNewCode by remember { mutableStateOf(false) }
    var confirmKick by remember { mutableStateOf(false) }
    var confirmForget by remember { mutableStateOf(false) }
    var editPermanentDialog by remember { mutableStateOf(false) }
    var permanentInput by remember { mutableStateOf("") }
    var showQrDialog by remember { mutableStateOf(false) }
    val pairing by app.pairing.flow.collectAsState()
    var showA11yGuide by remember { mutableStateOf(false) }
    val perms = rememberPermissions()

    val projection = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        val data = r.data
        if (r.resultCode == Activity.RESULT_OK && data != null) {
            HostService.start(ctx, r.resultCode, data)
        } else {
            scope.launch { snackbar.showSnackbar(ctx.getString(R.string.share_cancelled)) }
        }
    }
    fun askProjection() {
        val mpm = ctx.getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        projection.launch(mpm.createScreenCaptureIntent())
    }
    // 先要通知和录音（声音共享）权限，不管给不给都接着请求录屏
    val runtime = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        perms.refresh()
        askProjection()
    }
    fun start() {
        HostState.update { it.copy(stoppedReason = null) }
        val needed = buildList {
            if (Build.VERSION.SDK_INT >= 33 && !perms.notifications) add(Manifest.permission.POST_NOTIFICATIONS)
            if (Build.VERSION.SDK_INT >= 29 && !perms.audio) add(Manifest.permission.RECORD_AUDIO)
        }
        if (needed.isNotEmpty()) runtime.launch(needed.toTypedArray()) else askProjection()
    }

    Box(
        modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState()),
        contentAlignment = Alignment.TopCenter,
    ) {
    Column(
        Modifier
            .widthIn(max = ContentMaxWidth)
            .fillMaxWidth()
            .padding(bottom = 28.dp),
    ) {
        PageHeader(title = stringResource(R.string.share_title))

        AnimatedContent(
            targetState = st.running,
            transitionSpec = {
                (fadeIn(tween(260, easing = FastOutSlowInEasing)) +
                    scaleIn(tween(260, easing = FastOutSlowInEasing), initialScale = 0.97f))
                    .togetherWith(
                        fadeOut(tween(180, easing = FastOutSlowInEasing)) +
                            scaleOut(tween(180, easing = FastOutSlowInEasing), targetScale = 0.98f),
                    )
            },
            label = "shareStateTransition",
        ) { running ->
        Column(Modifier.fillMaxWidth()) {
        if (!running) {
            Card(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 4.dp),
                shape = RoundedCornerShape(22.dp),
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
                border = cardBorder(),
            ) {
                Column(Modifier.padding(22.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Box(
                        Modifier
                            .size(60.dp)
                            .clip(RoundedCornerShape(20.dp))
                            .background(Brand.gradient),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.AutoMirrored.Outlined.ScreenShare, null, tint = androidx.compose.ui.graphics.Color.White, modifier = Modifier.size(32.dp))
                    }
                    Spacer(Modifier.height(14.dp))
                    Text(stringResource(R.string.share_intro_title), style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
                    Spacer(Modifier.height(6.dp))
                    Text(
                        stringResource(R.string.share_intro_body),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                    st.stoppedReason?.let {
                        Spacer(Modifier.height(10.dp))
                        Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium, textAlign = TextAlign.Center)
                    }
                    Spacer(Modifier.height(18.dp))
                    Button(onClick = { start() }, shape = RoundedCornerShape(14.dp), modifier = Modifier.fillMaxWidth().height(48.dp)) {
                        Text(stringResource(R.string.share_start), style = MaterialTheme.typography.titleSmall)
                    }
                }
            }
        } else {
            UnifiedHostPanel(
                code = st.code,
                server = st.server,
                pairingCode = pairing?.code,
                permanentCode = pairing?.permanentCode,
                pairingLocked = pairing?.locked == true,
                pairedCount = pairing?.paired?.size ?: 0,
                onCopyCode = {
                    st.code?.let { app.clipboard.write(Code.format(it)) }
                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.copied)) }
                },
                onCopyPairing = {
                    pairing?.code?.let { app.clipboard.write(Code.format(it)) }
                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.copied)) }
                },
                onShowQr = { if (st.code != null) showQrDialog = true },
                onShareText = {
                    st.code?.let { c ->
                        val p = pairing?.takeIf { !it.locked }?.code
                        val text = if (p != null) {
                            ctx.getString(R.string.share_codes_message, Code.format(c), Code.format(p))
                        } else {
                            ctx.getString(R.string.share_code_message, Code.format(c))
                        }
                        ctx.startActivity(
                            Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text), null),
                        )
                    }
                },
                onNewPairing = { HostService.newPairingCode() },
                onCopyPermanent = {
                    pairing?.permanentCode?.let { app.clipboard.write(Code.format(it)) }
                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.copied)) }
                },
                onNewPermanent = { app.newPermanentPairingCode() },
                onEditPermanent = {
                    permanentInput = pairing?.permanentCode.orEmpty()
                    editPermanentDialog = true
                },
                onDisablePermanent = { app.setPermanentPairingCode(null) },
                onForgetPaired = { confirmForget = true },
                onNewCode = { confirmNewCode = true },
                onStop = { if (st.viewers.isEmpty()) HostService.stop(ctx) else confirmStop = true },
            )

            SectionTitle(stringResource(R.string.share_viewers), count = st.viewers.size.takeIf { it > 0 })
            SettingsGroupCard {
                if (st.viewers.isEmpty()) {
                    Text(
                        stringResource(R.string.share_no_viewers),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.padding(horizontal = 18.dp, vertical = 14.dp),
                    )
                } else {
                    st.viewers.forEachIndexed { idx, v ->
                        if (idx > 0) {
                            HorizontalDivider(
                                Modifier.padding(horizontal = 16.dp),
                                thickness = 0.5.dp,
                                color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
                            )
                        }
                        Row(Modifier.padding(horizontal = 18.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                            Box(Modifier.size(8.dp).clip(CircleShape).background(Brand.good))
                            Spacer(Modifier.width(12.dp))
                            Column(Modifier.weight(1f)) {
                                Text(v.name.ifBlank { stringResource(R.string.unknown_device) }, style = MaterialTheme.typography.bodyLarge)
                                Text(
                                    "${v.ip} · " + stringResource(R.string.session_safety, v.safety),
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    }
                    HorizontalDivider(
                        Modifier.padding(top = 4.dp),
                        thickness = 0.5.dp,
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.65f),
                    )
                    TextButton(onClick = { confirmKick = true }, modifier = Modifier.padding(horizontal = 8.dp)) {
                        Text(stringResource(R.string.share_kick_all), color = MaterialTheme.colorScheme.error)
                    }
                }
            }
        }
        }
        }

        SectionTitle(stringResource(R.string.permissions))
        SettingsGroupCard {
            PermissionRow(
                icon = Icons.Outlined.TouchApp,
                title = stringResource(R.string.perm_control),
                desc = stringResource(R.string.perm_control_desc),
                granted = perms.accessibility,
                action = stringResource(R.string.turn_on),
                onAction = { showA11yGuide = true },
            )
            if (Build.VERSION.SDK_INT >= 29) {
                HorizontalDivider(Modifier.padding(start = 52.dp, end = 16.dp), thickness = 0.5.dp, color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
                PermissionRow(
                    icon = Icons.AutoMirrored.Outlined.VolumeUp,
                    title = stringResource(R.string.perm_audio),
                    desc = stringResource(R.string.perm_audio_desc),
                    granted = perms.audio,
                    action = stringResource(R.string.allow),
                    onAction = { runtime.launch(arrayOf(Manifest.permission.RECORD_AUDIO)) },
                    problem = st.audioProblem.takeIf { st.running },
                )
            }
            if (Build.VERSION.SDK_INT >= 33) {
                HorizontalDivider(Modifier.padding(start = 52.dp, end = 16.dp), thickness = 0.5.dp, color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
                PermissionRow(
                    icon = Icons.Outlined.Notifications,
                    title = stringResource(R.string.perm_notifications),
                    desc = stringResource(R.string.perm_notifications_desc),
                    granted = perms.notifications,
                    action = stringResource(R.string.allow),
                    onAction = { runtime.launch(arrayOf(Manifest.permission.POST_NOTIFICATIONS)) },
                )
            }
            HorizontalDivider(Modifier.padding(start = 52.dp, end = 16.dp), thickness = 0.5.dp, color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
            PermissionRow(
                icon = Icons.Outlined.BatteryAlert,
                title = stringResource(R.string.perm_battery),
                desc = stringResource(R.string.perm_battery_desc),
                granted = perms.battery,
                action = stringResource(R.string.allow),
                onAction = { requestIgnoreBattery(ctx) },
            )
        }
    }
    }

    if (confirmStop) {
        ConfirmDialog(
            title = stringResource(R.string.share_stop_title),
            text = pluralStringResource(R.plurals.share_stop_text, st.viewers.size, st.viewers.size),
            confirm = stringResource(R.string.share_stop),
            destructive = true,
            onDismiss = { confirmStop = false },
            onConfirm = {
                confirmStop = false
                HostService.stop(ctx)
            },
        )
    }
    if (confirmNewCode) {
        ConfirmDialog(
            title = stringResource(R.string.share_new_code_title),
            text = stringResource(R.string.share_new_code_text),
            confirm = stringResource(R.string.share_new_code),
            onDismiss = { confirmNewCode = false },
            onConfirm = {
                confirmNewCode = false
                HostService.newCode()
            },
        )
    }
    if (confirmKick) {
        ConfirmDialog(
            title = stringResource(R.string.share_kick_all),
            text = stringResource(R.string.share_kick_text),
            confirm = stringResource(R.string.disconnect),
            destructive = true,
            onDismiss = { confirmKick = false },
            onConfirm = {
                confirmKick = false
                HostService.kickAll()
            },
        )
    }
    if (confirmForget) {
        val currentPaired = pairing?.paired.orEmpty()
        PairedDevicesDialog(
            devices = currentPaired,
            onRemoveOne = { key ->
                app.forgetPairedOne(key)
                if (currentPaired.size <= 1) confirmForget = false
            },
            onForgetAll = {
                confirmForget = false
                app.forgetPaired()
            },
            onDismiss = { confirmForget = false },
        )
    }
    if (showA11yGuide) {
        AccessibilityGuide(onDismiss = { showA11yGuide = false })
    }
    if (editPermanentDialog) {
        val digitsOnly = permanentInput.filter(Char::isDigit).take(6)
        AlertDialog(
            onDismissRequest = { editPermanentDialog = false },
            title = { Text(stringResource(R.string.share_perm_title)) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(
                        stringResource(R.string.share_perm_hint),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = digitsOnly,
                        onValueChange = { permanentInput = it.filter(Char::isDigit).take(6) },
                        singleLine = true,
                        label = { Text(stringResource(R.string.share_perm_input_label)) },
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            },
            confirmButton = {
                TextButton(
                    enabled = digitsOnly.length == 6,
                    onClick = {
                        app.setPermanentPairingCode(digitsOnly)
                        editPermanentDialog = false
                    },
                ) { Text(stringResource(R.string.save)) }
            },
            dismissButton = {
                TextButton(onClick = { editPermanentDialog = false }) { Text(stringResource(R.string.cancel)) }
            },
        )
    }

    if (showQrDialog && st.code != null) {
        val cfg = app.settings.value
        val acc = app.account.state.value
        val locked = BuildConfig.LOCK_SERVERS || (acc.enabled && acc.loggedIn)
        val pairedCount = pairing?.paired?.size ?: 0
        val sdCreds = remember(showQrDialog, cfg.scandropUrl, locked) {
            if (cfg.scandropUrl.isNotBlank() || BuildConfig.DEFAULT_SCANDROP_URL.isNotBlank()) {
                app.scandrop.ensureRoomCredentials()
            } else null
        }
        val qrUri = remember(st.code, pairing?.code, pairing?.locked, cfg.server, cfg.fingerprint, locked, sdCreds) {
            QrInvite.formatDevice(
                code = st.code!!,
                pairing = pairing?.takeIf { !it.locked }?.code,
                name = app.settings.deviceName(),
                server = if (locked) null else cfg.server.takeIf { it.isNotBlank() },
                fp = if (locked) null else cfg.fingerprint.ifBlank { cfg.learnedFp.orEmpty() }.takeIf { it.isNotBlank() },
                sdRoom = sdCreds?.first,
                sdKey = sdCreds?.second,
            )
        }
        QrShareDialog(
            title = stringResource(R.string.qr_host_title),
            subtitle = when {
                sdCreds != null && pairedCount > 0 -> stringResource(R.string.qr_host_unified_paired_subtitle, pairedCount)
                sdCreds != null -> stringResource(R.string.qr_host_unified_subtitle)
                pairedCount > 0 -> stringResource(R.string.qr_host_paired_subtitle, pairedCount)
                else -> stringResource(R.string.qr_host_subtitle)
            },
            uri = qrUri,
            onDismiss = { showQrDialog = false },
        )
    }
}

/**
 * UU 远程风格一体化被控主面板：
 * 将本机控制码、连接配对码、复制/二维码/分享入口、更换控制码与停止共享整合到同一张清晰面板中，
 * 消除原来两张不同底色卡片 + 重复分享二维码按钮 + 散落底部按钮的碎片化问题。
 */
@Composable
private fun UnifiedHostPanel(
    code: String?,
    server: ServerState,
    pairingCode: String?,
    permanentCode: String?,
    pairingLocked: Boolean,
    pairedCount: Int,
    onCopyCode: () -> Unit,
    onCopyPairing: () -> Unit,
    onShowQr: () -> Unit,
    onShareText: () -> Unit,
    onNewPairing: () -> Unit,
    onCopyPermanent: () -> Unit,
    onNewPermanent: () -> Unit,
    onEditPermanent: () -> Unit,
    onDisablePermanent: () -> Unit,
    onForgetPaired: () -> Unit,
    onNewCode: () -> Unit,
    onStop: () -> Unit,
) {
    val ctx = LocalContext.current
    var revealPairing by remember { mutableStateOf(false) }
    var revealPermanent by remember { mutableStateOf(false) }

    Card(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 4.dp),
        shape = RoundedCornerShape(22.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
        border = cardBorder(),
    ) {
        Column(Modifier.padding(18.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            // 顶部状态条
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(8.dp).clip(CircleShape).background(serverColor(server)))
                Spacer(Modifier.width(8.dp))
                Text(
                    if (server == ServerState.Connected) stringResource(R.string.share_ready) else Messages.server(ctx, server),
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.weight(1f),
                )
                FilledTonalButton(
                    onClick = onShowQr,
                    enabled = code != null,
                    shape = RoundedCornerShape(12.dp),
                ) {
                    Icon(Icons.Outlined.QrCode2, null, Modifier.size(17.dp))
                    Spacer(Modifier.width(6.dp))
                    Text(stringResource(R.string.qr_share_device))
                }
            }

            // 本机控制码大字展示区
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    Modifier.padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(
                            stringResource(R.string.share_your_code),
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Spacer(Modifier.height(4.dp))
                        Text(
                            code?.let { Code.format(it) } ?: "––– –––",
                            style = CodeStyle,
                            color = MaterialTheme.colorScheme.onSurface.copy(alpha = if (server == ServerState.Connected) 1f else 0.45f),
                        )
                    }
                    IconButton(onClick = onCopyCode, enabled = code != null) {
                        Icon(Icons.Outlined.ContentCopy, stringResource(R.string.copy))
                    }
                    IconButton(onClick = onShareText, enabled = code != null) {
                        Icon(Icons.Outlined.Share, stringResource(R.string.share))
                    }
                }
            }

            // 配对码与已配对管理行
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                border = cardBorder(alpha = 0.55f),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(start = 16.dp, end = 8.dp, top = 10.dp, bottom = 8.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            val subLabel = if (pairedCount > 0) {
                                stringResource(R.string.share_pairing) + " · " + stringResource(R.string.share_paired_ready, pairedCount)
                            } else {
                                stringResource(R.string.share_pairing)
                            }
                            Text(
                                subLabel,
                                style = MaterialTheme.typography.labelMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            Spacer(Modifier.height(2.dp))
                            Text(
                                when {
                                    pairingLocked -> stringResource(R.string.share_pairing_locked)
                                    pairingCode == null -> "––– –––"
                                    pairedCount == 0 || revealPairing -> Code.format(pairingCode)
                                    else -> "••• •••"
                                },
                                fontFamily = if (pairingLocked) null else Mono,
                                style = if (pairingLocked) MaterialTheme.typography.bodySmall else MaterialTheme.typography.titleLarge,
                                color = if (pairingLocked) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface,
                            )
                        }
                        if (!pairingLocked && pairingCode != null) {
                            if (pairedCount > 0) {
                                IconButton(onClick = { revealPairing = !revealPairing }) {
                                    Icon(
                                        if (revealPairing) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                                        null,
                                        Modifier.size(19.dp),
                                    )
                                }
                            }
                            IconButton(onClick = onCopyPairing) {
                                Icon(Icons.Outlined.ContentCopy, stringResource(R.string.copy), Modifier.size(19.dp))
                            }
                        }
                        IconButton(onClick = onNewPairing, enabled = pairingCode != null) {
                            Icon(Icons.Outlined.Refresh, stringResource(R.string.share_pairing_new), Modifier.size(19.dp))
                        }
                    }
                    if (pairedCount > 0) {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                            TextButton(onClick = onForgetPaired) {
                                Text(
                                    pluralStringResource(R.plurals.share_forget_paired, pairedCount, pairedCount),
                                    color = MaterialTheme.colorScheme.error,
                                    style = MaterialTheme.typography.labelMedium,
                                )
                            }
                        }
                    }
                }
            }

            // 永久连接码（常用设备长期免密直连）
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                border = cardBorder(alpha = 0.55f),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(start = 16.dp, end = 8.dp, top = 10.dp, bottom = 8.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(
                                stringResource(R.string.share_perm_title),
                                style = MaterialTheme.typography.labelMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            Spacer(Modifier.height(2.dp))
                            Text(
                                when {
                                    permanentCode == null -> stringResource(R.string.share_perm_off)
                                    revealPermanent -> Code.format(permanentCode)
                                    else -> "••• •••"
                                },
                                fontFamily = if (permanentCode == null) null else Mono,
                                style = if (permanentCode == null) MaterialTheme.typography.bodySmall else MaterialTheme.typography.titleLarge,
                                color = if (permanentCode == null) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                            )
                        }
                        if (permanentCode != null) {
                            IconButton(onClick = { revealPermanent = !revealPermanent }) {
                                Icon(
                                    if (revealPermanent) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                                    null,
                                    Modifier.size(19.dp),
                                )
                            }
                            IconButton(onClick = onCopyPermanent) {
                                Icon(Icons.Outlined.ContentCopy, stringResource(R.string.copy), Modifier.size(19.dp))
                            }
                            IconButton(onClick = onNewPermanent) {
                                Icon(Icons.Outlined.Refresh, stringResource(R.string.share_pairing_new), Modifier.size(19.dp))
                            }
                        } else {
                            FilledTonalButton(onClick = onNewPermanent, shape = RoundedCornerShape(10.dp)) {
                                Text(stringResource(R.string.share_perm_enable), style = MaterialTheme.typography.labelMedium)
                            }
                        }
                    }
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                        TextButton(onClick = onEditPermanent) {
                            Text(stringResource(R.string.share_perm_custom), style = MaterialTheme.typography.labelMedium)
                        }
                        if (permanentCode != null) {
                            TextButton(onClick = onDisablePermanent) {
                                Text(
                                    stringResource(R.string.share_perm_disable),
                                    color = MaterialTheme.colorScheme.error,
                                    style = MaterialTheme.typography.labelMedium,
                                )
                            }
                        }
                    }
                }
            }

            // 底部控制操作栏：更换控制码 + 停止共享
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedButton(
                    onClick = onNewCode,
                    modifier = Modifier.weight(1f).height(44.dp),
                    shape = RoundedCornerShape(13.dp),
                    enabled = server == ServerState.Connected,
                ) {
                    Icon(Icons.Outlined.Refresh, null, Modifier.size(17.dp))
                    Spacer(Modifier.width(6.dp))
                    Text(stringResource(R.string.share_new_code_button), maxLines = 1)
                }
                Button(
                    onClick = onStop,
                    modifier = Modifier.weight(1f).height(44.dp),
                    shape = RoundedCornerShape(13.dp),
                    colors = ButtonDefaults.buttonColors(containerColor = MaterialTheme.colorScheme.error),
                ) {
                    Text(stringResource(R.string.share_stop), maxLines = 1)
                }
            }
        }
    }
}

@Composable
private fun PermissionRow(
    icon: ImageVector,
    title: String,
    desc: String,
    granted: Boolean,
    action: String,
    onAction: () -> Unit,
    problem: String? = null,
) {
    Row(Modifier.padding(start = 20.dp, end = 12.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(icon, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Text(desc, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            problem?.let {
                Text(
                    it,
                    style = MaterialTheme.typography.bodySmall,
                    color = Brand.warnText(MaterialTheme.colorScheme.background.red < 0.5f),
                )
            }
        }
        Spacer(Modifier.width(8.dp))
        if (granted) {
            Icon(
                Icons.Outlined.CheckCircle,
                stringResource(R.string.granted),
                tint = Brand.goodText(MaterialTheme.colorScheme.background.red < 0.5f),
                modifier = Modifier.padding(12.dp),
            )
        } else {
            FilledTonalButton(onClick = onAction) { Text(action) }
        }
    }
}

/** 开启无障碍服务的引导（包括 Android 13 起侧载应用要先"允许受限制的设置"） */
@Composable
private fun AccessibilityGuide(onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Outlined.TouchApp, null) },
        title = { Text(stringResource(R.string.a11y_guide_title)) },
        text = {
            Column {
                Text(stringResource(R.string.a11y_guide_steps))
                if (Build.VERSION.SDK_INT >= 33) {
                    Spacer(Modifier.height(12.dp))
                    Text(
                        stringResource(R.string.a11y_guide_restricted),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                onDismiss()
                runCatching { ctx.startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            }) { Text(stringResource(R.string.open_settings)) }
        },
        dismissButton = {
            if (Build.VERSION.SDK_INT >= 33) {
                TextButton(onClick = {
                    onDismiss()
                    runCatching {
                        ctx.startActivity(
                            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", ctx.packageName, null))
                                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                        )
                    }
                }) { Text(stringResource(R.string.app_info)) }
            } else {
                TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) }
            }
        },
    )
}

/** 各项权限的当前状态（回到前台时刷新） */
class PermissionState(private val ctx: Context) {
    var accessibility by mutableStateOf(false)
    var audio by mutableStateOf(false)
    var notifications by mutableStateOf(false)
    var battery by mutableStateOf(false)
    var version by mutableIntStateOf(0)

    fun refresh() {
        accessibility = InputService.isEnabled(ctx)
        audio = Build.VERSION.SDK_INT < 29 || granted(Manifest.permission.RECORD_AUDIO)
        notifications = Build.VERSION.SDK_INT < 33 || granted(Manifest.permission.POST_NOTIFICATIONS)
        battery = (ctx.getSystemService(Context.POWER_SERVICE) as PowerManager).isIgnoringBatteryOptimizations(ctx.packageName)
        version++
    }

    private fun granted(p: String) = ctx.checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED
}

@Composable
private fun rememberPermissions(): PermissionState {
    val ctx = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val state = remember { PermissionState(ctx).apply { refresh() } }
    val a11y by InputService.connected.collectAsState()
    LaunchedEffect(a11y) { state.refresh() }
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_RESUME) state.refresh() }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }
    return state
}

@SuppressLint("BatteryLife")
private fun requestIgnoreBattery(ctx: Context) {
    val i = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${ctx.packageName}"))
    runCatching { ctx.startActivity(i) }.onFailure {
        runCatching { ctx.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)) }
    }
}
