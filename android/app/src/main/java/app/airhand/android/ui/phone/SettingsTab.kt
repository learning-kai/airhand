package app.airhand.android.ui.phone

import android.app.Activity
import android.content.Intent
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.outlined.Logout
import androidx.compose.material.icons.automirrored.outlined.Send
import androidx.compose.material.icons.automirrored.outlined.VolumeOff
import androidx.compose.material.icons.automirrored.outlined.VolumeUp
import androidx.compose.material.icons.outlined.AspectRatio
import androidx.compose.material.icons.outlined.BugReport
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.CloudDownload
import androidx.compose.material.icons.outlined.CloudSync
import androidx.compose.material.icons.outlined.CloudUpload
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.DarkMode
import androidx.compose.material.icons.outlined.DeleteSweep
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material.icons.outlined.Gesture
import androidx.compose.material.icons.outlined.HdrOn
import androidx.compose.material.icons.outlined.HighQuality
import androidx.compose.material.icons.outlined.History
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Key
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.KeyboardAlt
import androidx.compose.material.icons.outlined.Link
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Mouse
import androidx.compose.material.icons.outlined.Navigation
import androidx.compose.material.icons.outlined.NearMe
import androidx.compose.material.icons.outlined.NewReleases
import androidx.compose.material.icons.outlined.NotificationsActive
import androidx.compose.material.icons.outlined.PanTool
import androidx.compose.material.icons.outlined.Person
import androidx.compose.material.icons.outlined.PhotoCamera
import androidx.compose.material.icons.outlined.PhotoLibrary
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Restore
import androidx.compose.material.icons.outlined.Schedule
import androidx.compose.material.icons.outlined.ScreenRotation
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material.icons.outlined.Speed
import androidx.compose.material.icons.outlined.SportsEsports
import androidx.compose.material.icons.outlined.SwapVert
import androidx.compose.material.icons.outlined.SwipeVertical
import androidx.compose.material.icons.outlined.Sync
import androidx.compose.material.icons.outlined.SystemUpdate
import androidx.compose.material.icons.outlined.TouchApp
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.outlined.Update
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material.icons.outlined.ExpandLess
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.material.icons.outlined.PictureInPictureAlt
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material.icons.outlined.Waves
import androidx.compose.material.icons.outlined.ZoomIn
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Checkbox
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import app.airhand.android.ui.YunshuSwitch
import androidx.compose.material3.Text
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.airhand.android.AirhandApp
import app.airhand.android.BuildConfig
import app.airhand.android.R
import app.airhand.android.core.AirhandInvite
import app.airhand.android.core.Code
import app.airhand.android.core.CrashLog
import app.airhand.android.core.Native
import app.airhand.android.core.Preset
import app.airhand.android.core.QrInvite
import app.airhand.android.core.TransferHistory
import app.airhand.android.core.UpdateChannel
import app.airhand.android.core.UpdateProblem
import app.airhand.android.core.UpdateState
import app.airhand.android.data.AccountManager
import app.airhand.android.data.SessionMenuStyle
import app.airhand.android.data.Settings
import app.airhand.android.data.ShareConfig
import app.airhand.android.data.ThemeMode
import app.airhand.android.data.TouchMode
import app.airhand.android.data.WebDavSync
import app.airhand.android.data.WheelMode
import app.airhand.android.host.HostService
import app.airhand.android.host.HostState
import app.airhand.android.ui.ChangePasswordDialog
import app.airhand.android.ui.ChoiceDialog
import app.airhand.android.ui.ContentMaxWidth
import app.airhand.android.ui.QrImportDialog
import app.airhand.android.ui.QrScannerActivity
import app.airhand.android.ui.QrShareDialog
import app.airhand.android.ui.cardBorder
import app.airhand.android.ui.ConfirmDialog
import app.airhand.android.ui.EditTextDialog
import app.airhand.android.ui.AutoKeyboardChoice
import app.airhand.android.ui.KeyRemapSection
import app.airhand.android.ui.Messages
import app.airhand.android.ui.PageHeader
import app.airhand.android.ui.SectionTitle
import app.airhand.android.ui.SettingsGroupCard
import app.airhand.android.ui.session.Gestures
import app.airhand.android.ui.snapPercent
import app.airhand.android.ui.theme.Brand
import app.airhand.android.ui.theme.Mono
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** 一级设置分类（精简规整为 5 大清晰分组，零冗余且不丢失任何功能） */
private enum class SettingsCategory {
    CONNECTION,
    DISPLAY_AUDIO,
    INPUT,
    TRANSFER_SYNC,
    ABOUT,
}

/** "设置"页：5 大清晰分类导航 + 二级详情页，所有设置保存在应用私有目录里 */
@Composable
fun SettingsTab(
    modifier: Modifier,
    snackbar: SnackbarHostState,
    onScannedInvite: (AirhandInvite) -> String? = { null },
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val s by app.settings.flow.collectAsState()
    val account by app.account.state.collectAsState()
    val accountMode = BuildConfig.AUTH_URL.isNotBlank()
    val server by app.controller.server.collectAsState()
    val devices by app.devices.flow.collectAsState()
    val transferHistory by TransferHistory.items.collectAsState()
    val host by HostState.flow.collectAsState()
    val paired = app.pairing.flow.collectAsState().value?.paired?.size ?: 0
    val crashes by CrashLog.summary.collectAsState()
    val update by app.updater.state.collectAsState()
    var category by remember { mutableStateOf<SettingsCategory?>(null) }
    var dialog by remember { mutableStateOf<String?>(null) }
    val syncScope = app.account.syncScope
    var webdavBusy by remember(syncScope) { mutableStateOf(false) }
    var webdavProfiles by remember(syncScope) { mutableStateOf<List<WebDavSync.ProfileSummary>>(emptyList()) }
    var webdavBackups by remember(syncScope) { mutableStateOf<List<WebDavSync.BackupEntry>>(emptyList()) }
    var webdavSelectedBackup by remember(syncScope) { mutableStateOf<String?>(null) }
    var webdavExpanded by remember(syncScope) { mutableStateOf(false) }
    var proVideoExpanded by remember { mutableStateOf(false) }
    var proTouchExpanded by remember { mutableStateOf(false) }
    var proTransferExpanded by remember { mutableStateOf(false) }
    var showChangePassword by remember(syncScope) { mutableStateOf(false) }
    var showLogoutConfirm by remember(syncScope) { mutableStateOf(false) }
    var loggedSessions by remember(syncScope) { mutableStateOf<List<AccountManager.LoggedInSession>>(emptyList()) }
    var sessionsBusy by remember(syncScope) { mutableStateOf(false) }
    var kickingSessionId by remember(syncScope) { mutableStateOf<String?>(null) }
    var switchingAccount by remember { mutableStateOf<String?>(null) }
    val pcQrScanLauncher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { res ->
        if (res.resultCode != Activity.RESULT_OK) return@rememberLauncherForActivityResult
        val raw = res.data?.getStringExtra(QrScannerActivity.EXTRA_QR_RESULT)?.trim().orEmpty()
        if (raw.isEmpty()) return@rememberLauncherForActivityResult
        val inv = QrInvite.parse(raw)
        if (inv == null) {
            scope.launch { snackbar.showSnackbar(ctx.getString(R.string.qr_invalid)) }
            return@rememberLauncherForActivityResult
        }
        val err = onScannedInvite(inv)
        if (err != null) scope.launch { snackbar.showSnackbar(err) }
    }
    BackHandler(enabled = category != null) { category = null }
    LaunchedEffect(category, webdavExpanded, syncScope) {
        if (category == SettingsCategory.TRANSFER_SYNC && accountMode && account.loggedIn) {
            sessionsBusy = true
            withContext(Dispatchers.IO) { app.account.listSessions() }
                .onSuccess { loggedSessions = it }
            sessionsBusy = false
        }
        if (category == SettingsCategory.TRANSFER_SYNC && (accountMode || (webdavExpanded && s.webdavUrl.isNotBlank())) && webdavProfiles.isEmpty()) {
            withContext(Dispatchers.IO) {
                WebDavSync.ensureProfileId(app)
                WebDavSync.testConnection(app.settings.value)
            }.onSuccess { res ->
                webdavProfiles = res.profiles
                webdavBackups = res.backups
            }
        }
    }

    AnimatedContent(
        targetState = category,
        transitionSpec = {
            val enteringDetail = targetState != null
            if (enteringDetail) {
                (slideInHorizontally(tween(280, easing = FastOutSlowInEasing)) { it / 6 } +
                    fadeIn(tween(240, easing = FastOutSlowInEasing)))
                    .togetherWith(
                        scaleOut(tween(220, easing = FastOutSlowInEasing), targetScale = 0.96f) +
                            slideOutHorizontally(tween(220, easing = FastOutSlowInEasing)) { -it / 14 } +
                            fadeOut(tween(160, easing = FastOutSlowInEasing)),
                    )
            } else {
                (scaleIn(tween(260, easing = FastOutSlowInEasing), initialScale = 0.96f) +
                    slideInHorizontally(tween(260, easing = FastOutSlowInEasing)) { -it / 14 } +
                    fadeIn(tween(240, easing = FastOutSlowInEasing)))
                    .togetherWith(
                        slideOutHorizontally(tween(220, easing = FastOutSlowInEasing)) { it / 6 } +
                            fadeOut(tween(160, easing = FastOutSlowInEasing)),
                    )
            }
        },
        modifier = modifier.fillMaxSize(),
        label = "settingsCategoryTransition",
    ) { current ->
    val pageScroll = rememberScrollState()
    val settingsMaxWidth = if (LocalConfiguration.current.screenWidthDp >= 720) 880.dp else ContentMaxWidth
    Box(
        Modifier
            .fillMaxSize()
            .verticalScroll(pageScroll),
        contentAlignment = Alignment.TopCenter,
    ) {
    Column(
        Modifier
            .widthIn(max = settingsMaxWidth)
            .fillMaxWidth()
            .padding(bottom = 28.dp),
    ) {
        if (current == null) {
            PageHeader(title = stringResource(R.string.tab_settings))
            val onText = stringResource(R.string.on)
            val offText = stringResource(R.string.off)
            val keyboardLabel = when {
                !s.autoShowKeyboard -> offText
                s.autoUseVirtualKeyboard -> stringResource(R.string.vi_keyboard)
                else -> stringResource(R.string.vi_ime)
            }
            val addressesLocked = BuildConfig.LOCK_SERVERS
            val connSummary = if (addressesLocked) {
                "${app.settings.deviceName()} · ${Messages.server(ctx, server)}"
            } else {
                "${s.server.ifBlank { "—" }} · ${Messages.server(ctx, server)}"
            }
            val displaySummary = "${themeModeName(s.themeMode)} · ${presetName(Preset.of(s.preset))} · ${stringResource(R.string.play_audio)} ${if (s.audio) onText else offText}"
            val inputSummary = "${touchModeName(s.touchMode)} · ${stringResource(R.string.auto_show_keyboard)} $keyboardLabel"
            val syncSummary = if (accountMode) {
                buildList {
                    if (account.phone.isNotBlank()) add(AccountManager.maskPhone(account.phone))
                    add(stringResource(R.string.account_sync_title))
                }.joinToString(" · ")
            } else {
                buildList {
                    if (!addressesLocked && s.scandropUrl.isNotBlank()) add("ScanDrop")
                    if (s.webdavUrl.isNotBlank()) add("WebDAV")
                    if (isEmpty()) add(stringResource(R.string.transfer_float_menu))
                }.joinToString(" · ")
            }

            // 2×2 柔和云雾 Bento 宫格分类卡片，避免单调长竖排
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 4.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    SettingsBentoTile(
                        icon = Icons.Outlined.Dns,
                        title = stringResource(R.string.cat_connection),
                        summary = connSummary,
                        accent = Color(0xFF4A78E8),
                        modifier = Modifier.weight(1f),
                    ) { category = SettingsCategory.CONNECTION }
                    SettingsBentoTile(
                        icon = Icons.Outlined.HighQuality,
                        title = stringResource(R.string.cat_display_audio),
                        summary = displaySummary,
                        accent = Color(0xFF8B6CEC),
                        modifier = Modifier.weight(1f),
                    ) { category = SettingsCategory.DISPLAY_AUDIO }
                }
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    SettingsBentoTile(
                        icon = Icons.Outlined.Mouse,
                        title = stringResource(R.string.cat_input_keys),
                        summary = inputSummary,
                        accent = Color(0xFF129B73),
                        modifier = Modifier.weight(1f),
                    ) { category = SettingsCategory.INPUT }
                    SettingsBentoTile(
                        icon = Icons.Outlined.CloudSync,
                        title = stringResource(if (accountMode) R.string.cat_transfer_account else R.string.cat_transfer_sync),
                        summary = syncSummary,
                        accent = Color(0xFF2B91A8),
                        modifier = Modifier.weight(1f),
                    ) { category = SettingsCategory.TRANSFER_SYNC }
                }
            }
            Spacer(Modifier.height(4.dp))
            CategoryRow(
                Icons.Outlined.Info,
                stringResource(R.string.cat_about_data),
                if (app.updater.enabled && update is UpdateState.Available) {
                    Messages.update(ctx, update)
                } else if (crashes.count > 0) {
                    "${stringResource(R.string.crash_log)} · ${pluralStringResource(R.plurals.crash_log_count, crashes.count, crashes.count, Messages.ago(ctx, crashes.latest))}"
                } else {
                    "${stringResource(R.string.version_value, BuildConfig.VERSION_NAME, Native.protocolVersion())} · ${stringResource(R.string.clear_devices_desc, devices.size)}"
                },
                accent = Color(0xFFD98A2B),
            ) { category = SettingsCategory.ABOUT }
        } else {
            val title = stringResource(
                when (current) {
                    SettingsCategory.CONNECTION -> R.string.cat_connection
                    SettingsCategory.DISPLAY_AUDIO -> R.string.cat_display_audio
                    SettingsCategory.INPUT -> R.string.cat_input_keys
                    SettingsCategory.TRANSFER_SYNC -> if (accountMode) R.string.cat_transfer_account else R.string.cat_transfer_sync
                    SettingsCategory.ABOUT -> R.string.cat_about_data
                },
            )
            Row(
                Modifier.padding(start = 8.dp, top = 12.dp, end = 20.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                IconButton(onClick = { category = null }) {
                    Icon(Icons.AutoMirrored.Outlined.ArrowBack, stringResource(R.string.back))
                }
                Text(title, style = MaterialTheme.typography.titleLarge)
            }

            when (current) {
                SettingsCategory.DISPLAY_AUDIO -> {
                    SectionTitle(stringResource(R.string.cat_video))
                    SettingsGroupCard {
                        Item(Icons.Outlined.DarkMode, stringResource(R.string.theme_mode), themeModeName(s.themeMode)) { dialog = "themeMode" }
                        Item(Icons.Outlined.HighQuality, stringResource(R.string.default_quality), presetName(Preset.of(s.preset))) { dialog = "preset" }
                        Toggle(
                            Icons.Outlined.PhotoLibrary,
                            stringResource(R.string.device_preview_setting),
                            stringResource(R.string.device_preview_setting_desc),
                            s.devicePreview,
                        ) { v ->
                            app.updateSettings { it.copy(devicePreview = v) }
                            if (!v) app.devicePreviews.clearBitmapsOnly()
                        }
                        Toggle(Icons.Outlined.ScreenRotation, stringResource(R.string.auto_rotate), stringResource(R.string.auto_rotate_desc), s.autoRotate) { v ->
                            app.updateSettings { it.copy(autoRotate = v) }
                        }
                        Toggle(
                            Icons.Outlined.VisibilityOff,
                            stringResource(R.string.floating_handle_auto_hide),
                            stringResource(R.string.floating_handle_auto_hide_desc),
                            s.floatingHandleAutoHide,
                        ) { v ->
                            app.updateSettings { it.copy(floatingHandleAutoHide = v) }
                        }
                        Toggle(
                            Icons.Outlined.PictureInPictureAlt,
                            stringResource(R.string.auto_pip_all),
                            stringResource(R.string.auto_pip_all_desc),
                            s.tabletAutoPip,
                        ) { v ->
                            app.updateSettings { it.copy(tabletAutoPip = v) }
                        }
                    }

                    SectionTitle(stringResource(R.string.cat_audio))
                    SettingsGroupCard {
                        Toggle(Icons.AutoMirrored.Outlined.VolumeUp, stringResource(R.string.play_audio), stringResource(R.string.play_audio_desc), s.audio) { v ->
                            app.updateSettings { it.copy(audio = v) }
                        }
                        Toggle(Icons.AutoMirrored.Outlined.VolumeOff, stringResource(R.string.mute_host_audio), stringResource(R.string.mute_host_audio_desc), s.muteHostAudio) { v ->
                            app.updateSettings { it.copy(muteHostAudio = v) }
                        }
                    }

                    ProSectionHeader(
                        expanded = proVideoExpanded,
                        onToggle = { proVideoExpanded = !proVideoExpanded },
                    )
                    if (proVideoExpanded) {
                        SettingsGroupCard {
                            Toggle(
                                Icons.Outlined.Tune,
                                "专业模式",
                                "解锁 7 档专业画质参数，并在首页显示地址直连、SSH 终端等极客连接入口",
                                s.advancedMode,
                            ) { v ->
                                app.updateSettings { it.copy(advancedMode = v) }
                            }
                            Toggle(Icons.Outlined.Sync, stringResource(R.string.av_sync), stringResource(R.string.av_sync_desc), s.avSync) { v ->
                                app.updateSettings { it.copy(avSync = v) }
                            }
                            Item(
                                Icons.Outlined.Tune,
                                stringResource(R.string.floating_handle_opacity),
                                stringResource(R.string.percent, s.floatingHandleOpacity),
                            ) { dialog = "floatOpacity" }
                            Item(
                                Icons.Outlined.Smartphone,
                                stringResource(R.string.session_menu_style),
                                stringResource(
                                    if (s.sessionMenuStyle == SessionMenuStyle.FLOATING) R.string.session_menu_style_floating
                                    else R.string.session_menu_style_sheet,
                                ),
                            ) { dialog = "menuStyle" }
                            if (s.tabletAutoPip) {
                                Toggle(
                                    Icons.Outlined.ScreenRotation,
                                    stringResource(R.string.pip_force_landscape),
                                    stringResource(R.string.pip_force_landscape_desc),
                                    s.pipForceLandscape,
                                ) { v ->
                                    app.updateSettings { it.copy(pipForceLandscape = v) }
                                }
                            }
                            Toggle(Icons.Outlined.HdrOn, stringResource(R.string.quality_hdr), stringResource(R.string.quality_hdr_desc), s.hdr) { v ->
                                app.updateSettings { it.copy(hdr = v) }
                            }
                            Toggle(Icons.Outlined.Speed, stringResource(R.string.show_stats), stringResource(R.string.show_stats_desc), s.showStats) { v ->
                                app.updateSettings { it.copy(showStats = v) }
                            }
                            Toggle(Icons.Outlined.AspectRatio, stringResource(R.string.adaptive_resolution), stringResource(R.string.adaptive_resolution_desc), s.adaptiveResolution) { v ->
                                app.updateSettings { it.copy(adaptiveResolution = v) }
                            }
                            Toggle(Icons.Outlined.VisibilityOff, stringResource(R.string.auto_privacy), stringResource(R.string.auto_privacy_desc), s.autoPrivacy) { v ->
                                app.updateSettings { it.copy(autoPrivacy = v) }
                            }
                        }
                    }
                }
                SettingsCategory.TRANSFER_SYNC -> {
                    SectionTitle(stringResource(R.string.cat_drop))
                    SettingsGroupCard {
                        Toggle(
                            Icons.Outlined.ContentPaste,
                            stringResource(R.string.transfer_enable_clip_sync),
                            stringResource(R.string.transfer_enable_clip_sync_desc),
                            s.enableClipboardSync,
                        ) { v ->
                            app.updateSettings { it.copy(enableClipboardSync = v) }
                        }
                        Toggle(
                            Icons.Outlined.PhotoLibrary,
                            stringResource(R.string.drop_original_quality),
                            stringResource(R.string.drop_original_quality_desc),
                            s.dropOriginalQuality,
                        ) { v ->
                            app.updateSettings { it.copy(dropOriginalQuality = v) }
                        }
                        Toggle(
                            Icons.Outlined.ContentPaste,
                            stringResource(R.string.drop_auto_paste),
                            stringResource(R.string.drop_auto_paste_desc),
                            s.dropAutoPaste,
                        ) { v ->
                            app.updateSettings { it.copy(dropAutoPaste = v) }
                        }
                        Toggle(
                            Icons.Outlined.PhotoCamera,
                            stringResource(R.string.transfer_float_menu),
                            stringResource(R.string.transfer_float_menu_desc),
                            s.transferFloatMenu,
                        ) { v ->
                            app.updateSettings { it.copy(transferFloatMenu = v) }
                        }
                    }

                    ProSectionHeader(
                        expanded = proTransferExpanded,
                        onToggle = { proTransferExpanded = !proTransferExpanded },
                    )
                    if (proTransferExpanded) {
                        SettingsGroupCard {
                            Toggle(
                                Icons.Outlined.NotificationsActive,
                                stringResource(R.string.transfer_notif_pin),
                                stringResource(R.string.transfer_notif_pin_desc),
                                s.transferNotificationPinned,
                            ) { v ->
                                app.updateSettings { it.copy(transferNotificationPinned = v) }
                            }
                            Toggle(
                                Icons.AutoMirrored.Outlined.Send,
                                stringResource(R.string.quick_transfer_bg_title),
                                stringResource(R.string.quick_transfer_bg_desc),
                                s.quickTransferBackground,
                            ) { v ->
                                app.updateSettings { it.copy(quickTransferBackground = v) }
                            }
                            if (s.quickTransferBackground) {
                                val selectedDev = devices.firstOrNull { it.code == s.quickTransferTargetCode }
                                val resolved = app.backgroundTransfer.resolveTarget(s, devices)
                                val targetDesc = when {
                                    selectedDev != null -> "${selectedDev.title().ifBlank { Code.format(selectedDev.code) }} (${Code.format(selectedDev.code)})"
                                    resolved != null -> "${stringResource(R.string.quick_transfer_target_auto)} · ${resolved.title().ifBlank { Code.format(resolved.code) }}"
                                    else -> stringResource(R.string.quick_transfer_target_none)
                                }
                                Item(
                                    Icons.Outlined.Computer,
                                    stringResource(R.string.quick_transfer_target_title),
                                    targetDesc,
                                ) { dialog = "quickTransferTarget" }
                            }
                            Toggle(
                                Icons.Outlined.CloudDownload,
                                stringResource(R.string.transfer_enable_clip_file_sync),
                                stringResource(R.string.transfer_enable_clip_file_sync_desc),
                                s.enableClipboardFileSync,
                            ) { v ->
                                app.updateSettings { it.copy(enableClipboardFileSync = v) }
                            }
                            Toggle(
                                Icons.Outlined.Link,
                                stringResource(R.string.transfer_enable_text_link_send),
                                stringResource(R.string.transfer_enable_text_link_send_desc),
                                s.enableTextLinkSend,
                            ) { v ->
                                app.updateSettings { it.copy(enableTextLinkSend = v) }
                            }
                        }
                    }

                    if (!BuildConfig.LOCK_SERVERS) {
                        SectionTitle("ScanDrop")
                        SettingsGroupCard {
                            Item(
                                Icons.Outlined.Link,
                                stringResource(R.string.qr_scandrop_url),
                                s.scandropUrl.ifBlank { stringResource(R.string.webdav_url_empty) },
                            ) { dialog = "scandropUrl" }
                            Item(
                                Icons.Outlined.QrCode2,
                                stringResource(R.string.qr_scandrop_share),
                                enabled = s.scandropUrl.isNotBlank(),
                            ) {
                                if (s.scandropUrl.isBlank()) {
                                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.qr_scandrop_need_url)) }
                                } else {
                                    dialog = "scandropQrShare"
                                }
                            }
                            Item(
                                Icons.Outlined.QrCodeScanner,
                                stringResource(R.string.qr_scandrop_import),
                            ) { dialog = "scandropQrImport" }
                        }
                    }

                    if (!BuildConfig.LOCK_SERVERS && !accountMode) {
                        SectionTitle(stringResource(R.string.share_cfg_title))
                        SettingsGroupCard {
                            Item(
                                Icons.Outlined.Share,
                                stringResource(R.string.share_cfg_title),
                                stringResource(R.string.share_cfg_desc),
                            ) { dialog = "shareConfig" }
                        }
                    }

                    if (accountMode) {
                        SectionTitle(stringResource(R.string.account_section_title))
                        SettingsGroupCard {
                            Item(
                                Icons.Outlined.VerifiedUser,
                                AccountManager.maskPhone(account.phone).ifBlank { "—" },
                                stringResource(
                                    if (account.offlineGrace) R.string.account_status_offline_grace
                                    else R.string.account_status_verified,
                                ),
                            ) {}
                            if (account.savedAccounts.size > 1) {
                                Text(
                                    stringResource(R.string.auth_saved_accounts_title),
                                    style = MaterialTheme.typography.titleSmall,
                                    modifier = Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp),
                                )
                                account.savedAccounts.forEach { saved ->
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(horizontal = 16.dp, vertical = 8.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                                    ) {
                                        Text(
                                            saved.phone.takeIf { it.isNotBlank() }
                                                ?.let { AccountManager.maskPhone(it) }
                                                ?: saved.userId.take(16),
                                            modifier = Modifier.weight(1f),
                                            style = MaterialTheme.typography.bodyMedium,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (saved.active) {
                                            Text(
                                                stringResource(R.string.account_current),
                                                style = MaterialTheme.typography.labelMedium,
                                                color = MaterialTheme.colorScheme.primary,
                                            )
                                        } else {
                                            TextButton(
                                                enabled = switchingAccount == null,
                                                onClick = {
                                                    scope.launch {
                                                        switchingAccount = saved.userId
                                                        withContext(Dispatchers.IO) {
                                                            app.account.switchSavedAccount(saved.userId)
                                                        }.onSuccess { next ->
                                                            app.onAccountLoggedIn()
                                                            snackbar.showSnackbar(
                                                                ctx.getString(
                                                                    R.string.account_switched,
                                                                    AccountManager.maskPhone(next.phone),
                                                                ),
                                                            )
                                                        }.onFailure { e ->
                                                            snackbar.showSnackbar(
                                                                AccountManager.formatError(ctx, e.message),
                                                            )
                                                        }
                                                        switchingAccount = null
                                                    }
                                                },
                                            ) {
                                                Text(
                                                    if (switchingAccount == saved.userId) {
                                                        stringResource(R.string.connecting)
                                                    } else {
                                                        stringResource(R.string.auth_switch_account)
                                                    },
                                                )
                                            }
                                        }
                                    }
                                    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f))
                                }
                            }
                            Item(
                                Icons.Outlined.QrCodeScanner,
                                stringResource(R.string.auth_scan_pc_qr),
                                stringResource(R.string.auth_scan_pc_qr_desc),
                            ) {
                                pcQrScanLauncher.launch(Intent(ctx, QrScannerActivity::class.java))
                            }
                            Item(
                                Icons.Outlined.Person,
                                stringResource(R.string.account_add_account),
                                stringResource(R.string.account_add_account_desc),
                            ) {
                                if (!app.account.prepareAccountAddition()) {
                                    scope.launch {
                                        snackbar.showSnackbar(ctx.getString(R.string.account_add_failed))
                                    }
                                }
                            }
                            Item(
                                Icons.Outlined.Lock,
                                stringResource(if (account.passwordSet) R.string.account_change_password else R.string.account_set_password),
                                stringResource(if (account.passwordSet) R.string.account_password_set_desc else R.string.account_password_unset_desc),
                            ) { showChangePassword = true }
                            Item(
                                Icons.AutoMirrored.Outlined.Logout,
                                stringResource(R.string.account_logout_btn),
                                stringResource(R.string.account_logout_desc),
                            ) { showLogoutConfirm = true }
                        }

                        SectionTitle(
                            if (loggedSessions.isNotEmpty()) {
                                "${stringResource(R.string.account_sessions_title)} · ${loggedSessions.size}"
                            } else {
                                stringResource(R.string.account_sessions_title)
                            },
                        )
                        SettingsGroupCard {
                            if (loggedSessions.isEmpty()) {
                                Item(
                                    Icons.Outlined.Devices,
                                    stringResource(if (sessionsBusy) R.string.connecting else R.string.account_sessions_empty),
                                    stringResource(R.string.account_sessions_desc),
                                ) {
                                    if (!sessionsBusy) {
                                        scope.launch {
                                            sessionsBusy = true
                                            withContext(Dispatchers.IO) { app.account.listSessions() }
                                                .onSuccess { loggedSessions = it }
                                                .onFailure { e ->
                                                    snackbar.showSnackbar(AccountManager.formatError(ctx, e.message))
                                                }
                                            sessionsBusy = false
                                        }
                                    }
                                }
                            } else {
                                loggedSessions.forEach { sess ->
                                    val plat = when (sess.platform.lowercase()) {
                                        "windows" -> "Windows"
                                        "android" -> "Android"
                                        "macos" -> "macOS"
                                        "ios" -> "iOS"
                                        "linux" -> "Linux"
                                        else -> sess.platform.ifBlank { "Device" }
                                    }
                                    val timeDesc = if (sess.lastSeenAt > 0L) {
                                        stringResource(R.string.account_sessions_last_active, Messages.ago(ctx, sess.lastSeenAt * 1000L))
                                    } else ""
                                    val sub = buildList {
                                        add(plat)
                                        if (sess.isCurrent) add(stringResource(R.string.account_sessions_current))
                                        if (sess.ip.isNotBlank()) add(sess.ip)
                                        if (timeDesc.isNotBlank()) add(timeDesc)
                                    }.joinToString(" · ")
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(horizontal = 16.dp, vertical = 12.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        Icon(
                                            Icons.Outlined.Devices,
                                            contentDescription = null,
                                            tint = if (sess.isCurrent) Brand.good else MaterialTheme.colorScheme.onSurfaceVariant,
                                            modifier = Modifier.size(20.dp),
                                        )
                                        Spacer(Modifier.width(12.dp))
                                        Column(Modifier.weight(1f)) {
                                            Text(
                                                sess.deviceName,
                                                style = MaterialTheme.typography.bodyMedium,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            Text(
                                                sub,
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                maxLines = 2,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                        if (!sess.isCurrent) {
                                            Spacer(Modifier.width(8.dp))
                                            TextButton(
                                                enabled = kickingSessionId == null,
                                                onClick = {
                                                    scope.launch {
                                                        kickingSessionId = sess.id
                                                        withContext(Dispatchers.IO) { app.account.revokeSession(sess.id) }
                                                            .onSuccess { updated ->
                                                                loggedSessions = updated
                                                                snackbar.showSnackbar(ctx.getString(R.string.account_sessions_kicked))
                                                            }
                                                            .onFailure { e ->
                                                                snackbar.showSnackbar(AccountManager.formatError(ctx, e.message))
                                                            }
                                                        kickingSessionId = null
                                                    }
                                                },
                                            ) {
                                                Text(
                                                    stringResource(
                                                        if (kickingSessionId == sess.id) R.string.connecting
                                                        else R.string.account_sessions_kick,
                                                    ),
                                                    color = MaterialTheme.colorScheme.error,
                                                )
                                            }
                                        }
                                    }
                                    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f))
                                }
                            }
                            if (loggedSessions.any { !it.isCurrent }) {
                                Item(
                                    Icons.Outlined.DeleteSweep,
                                    stringResource(R.string.account_sessions_kick_all_others),
                                    stringResource(R.string.account_sessions_desc),
                                ) {
                                    if (kickingSessionId == null) {
                                        val count = loggedSessions.count { !it.isCurrent }
                                        scope.launch {
                                            kickingSessionId = "__all__"
                                            withContext(Dispatchers.IO) { app.account.revokeOtherSessions() }
                                                .onSuccess { updated ->
                                                    loggedSessions = updated
                                                    snackbar.showSnackbar(ctx.getString(R.string.account_sessions_kicked_others, count))
                                                }
                                                .onFailure { e ->
                                                    snackbar.showSnackbar(AccountManager.formatError(ctx, e.message))
                                                }
                                            kickingSessionId = null
                                        }
                                    }
                                }
                            }
                            Item(
                                Icons.Outlined.Refresh,
                                stringResource(R.string.account_sessions_refresh),
                                stringResource(R.string.account_sessions_desc),
                            ) {
                                if (!sessionsBusy) {
                                    scope.launch {
                                        sessionsBusy = true
                                        withContext(Dispatchers.IO) { app.account.listSessions() }
                                            .onSuccess { loggedSessions = it }
                                            .onFailure { e ->
                                                snackbar.showSnackbar(AccountManager.formatError(ctx, e.message))
                                            }
                                        sessionsBusy = false
                                    }
                                }
                            }
                        }

                        SectionTitle(stringResource(R.string.account_sync_title))
                        val accLastText = if (s.webdavLastSyncAt > 0L) {
                            stringResource(R.string.webdav_last_sync, Messages.ago(ctx, s.webdavLastSyncAt))
                        } else {
                            stringResource(R.string.webdav_never_synced)
                        }
                        SettingsGroupCard {
                            CheckRow(
                                Icons.Outlined.Devices,
                                stringResource(R.string.webdav_sync_devices),
                                stringResource(R.string.webdav_sync_devices_desc),
                                s.webdavSyncDevices,
                            ) { v -> app.updateSettings(skipAutoSync = true) { it.copy(webdavSyncDevices = v) } }
                            CheckRow(
                                Icons.Outlined.Tune,
                                stringResource(R.string.webdav_sync_settings),
                                stringResource(R.string.webdav_sync_settings_desc),
                                s.webdavSyncSettings,
                            ) { v -> app.updateSettings(skipAutoSync = true) { it.copy(webdavSyncSettings = v) } }
                            Item(
                                Icons.Outlined.CloudSync,
                                stringResource(R.string.webdav_sync_now),
                                if (webdavProfiles.isNotEmpty()) {
                                    "$accLastText · ${stringResource(R.string.account_sync_devices_count, webdavProfiles.size)}"
                                } else accLastText,
                                enabled = !webdavBusy,
                            ) {
                                if (!s.webdavSyncDevices && !s.webdavSyncSettings) {
                                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.webdav_select_one_scope)) }
                                    return@Item
                                }
                                webdavBusy = true
                                scope.launch {
                                    val sel = WebDavSync.Selection(WebDavSync.SOURCE_ALL, s.webdavSyncDevices, false, s.webdavSyncSettings)
                                    val res = withContext(Dispatchers.IO) { WebDavSync.pullOrSync(app, sel, uploadAfterMerge = true, scope = syncScope) }
                                    if (app.account.syncScope !== syncScope) return@launch
                                    webdavBusy = false
                                    res.onSuccess { r ->
                                        webdavProfiles = r.profiles
                                        snackbar.showSnackbar(ctx.getString(R.string.account_sync_ok))
                                    }.onFailure { e ->
                                        val msg = e.message.orEmpty()
                                        snackbar.showSnackbar(
                                            if (msg.contains("AUTH:")) AccountManager.formatError(ctx, msg)
                                            else ctx.getString(R.string.webdav_failed, msg),
                                        )
                                    }
                                }
                            }
                            Item(Icons.Outlined.CloudUpload, stringResource(R.string.account_sync_upload_overwrite), enabled = !webdavBusy) {
                                webdavBusy = true
                                scope.launch {
                                    val res = withContext(Dispatchers.IO) { WebDavSync.backup(app, syncScope) }
                                    if (app.account.syncScope !== syncScope) return@launch
                                    webdavBusy = false
                                    res.onSuccess { r ->
                                        webdavProfiles = r.profiles
                                        snackbar.showSnackbar(ctx.getString(R.string.account_sync_backup_ok))
                                    }.onFailure { e ->
                                        val msg = e.message.orEmpty()
                                        snackbar.showSnackbar(
                                            if (msg.contains("AUTH:")) AccountManager.formatError(ctx, msg)
                                            else ctx.getString(R.string.webdav_failed, msg),
                                        )
                                    }
                                }
                            }
                            Item(Icons.Outlined.CloudDownload, stringResource(R.string.account_sync_restore_cloud), enabled = !webdavBusy) {
                                if (!s.webdavSyncDevices && !s.webdavSyncSettings) {
                                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.webdav_select_one_scope)) }
                                    return@Item
                                }
                                webdavBusy = true
                                scope.launch {
                                    val sel = WebDavSync.Selection(WebDavSync.SOURCE_ALL, s.webdavSyncDevices, false, s.webdavSyncSettings)
                                    val res = withContext(Dispatchers.IO) { WebDavSync.pullOrSync(app, sel, uploadAfterMerge = false, scope = syncScope) }
                                    if (app.account.syncScope !== syncScope) return@launch
                                    webdavBusy = false
                                    res.onSuccess { r ->
                                        webdavProfiles = r.profiles
                                        snackbar.showSnackbar(ctx.getString(R.string.account_sync_restore_ok))
                                    }.onFailure { e ->
                                        val msg = e.message.orEmpty()
                                        snackbar.showSnackbar(
                                            if (msg.contains("AUTH:")) AccountManager.formatError(ctx, msg)
                                            else ctx.getString(R.string.webdav_failed, msg),
                                        )
                                    }
                                }
                            }
                        }

                        if (showChangePassword) {
                            ChangePasswordDialog(
                                phone = account.phone,
                                passwordSet = account.passwordSet,
                                onDone = { msg -> scope.launch { snackbar.showSnackbar(msg) } },
                                onDismiss = { showChangePassword = false },
                            )
                        }
                        if (showLogoutConfirm) {
                            ConfirmDialog(
                                title = stringResource(R.string.account_logout_btn),
                                text = stringResource(R.string.account_logout_desc),
                                confirm = stringResource(R.string.account_logout_btn),
                                destructive = true,
                                onDismiss = { showLogoutConfirm = false },
                                onConfirm = {
                                    showLogoutConfirm = false
                                    app.account.logout()
                                },
                            )
                        }
                    } else {
                    SectionTitle(stringResource(R.string.cat_cloud_sync))
                    val onText = stringResource(R.string.on)
                    val offText = stringResource(R.string.off)
                    val davSummary = if (s.webdavUrl.isBlank()) {
                        stringResource(R.string.webdav_not_configured)
                    } else {
                        val last = if (s.webdavLastSyncAt > 0L) Messages.ago(ctx, s.webdavLastSyncAt) else stringResource(R.string.webdav_never_synced)
                        stringResource(R.string.webdav_configured_summary, if (s.webdavAutoSync) onText else offText, last)
                    }
                    SettingsGroupCard {
                        Item(
                            if (webdavExpanded) Icons.Outlined.ExpandLess else Icons.Outlined.ExpandMore,
                            stringResource(R.string.cat_cloud_sync),
                            davSummary,
                        ) { webdavExpanded = !webdavExpanded }
                    }
                    if (webdavExpanded) {
                        SectionTitle(stringResource(R.string.webdav_section_server))
                        SettingsGroupCard {
                            Item(
                                Icons.Outlined.Link,
                                stringResource(R.string.webdav_url),
                                s.webdavUrl.ifBlank { stringResource(R.string.webdav_url_empty) },
                            ) { dialog = "webdavUrl" }
                            Item(
                                Icons.Outlined.Person,
                                stringResource(R.string.webdav_user),
                                s.webdavUser.ifBlank { stringResource(R.string.webdav_url_empty) },
                            ) { dialog = "webdavUser" }
                            Item(
                                Icons.Outlined.Lock,
                                stringResource(R.string.webdav_password),
                                if (s.webdavPassword.isNotEmpty()) stringResource(R.string.webdav_password_saved) else stringResource(R.string.webdav_url_empty),
                            ) { dialog = "webdavPassword" }
                            Item(
                                Icons.Outlined.Description,
                                stringResource(R.string.webdav_remote_file),
                                s.webdavRemoteFile.ifBlank { WebDavSync.DEFAULT_REMOTE_FILE },
                            ) { dialog = "webdavRemoteFile" }
                            Item(
                                Icons.Outlined.QrCode2,
                                stringResource(R.string.qr_webdav_share),
                                enabled = s.webdavUrl.isNotBlank(),
                            ) { dialog = "webdavQrShare" }
                            Item(
                                Icons.Outlined.QrCodeScanner,
                                stringResource(R.string.qr_webdav_import),
                            ) { dialog = "webdavQrImport" }
                            Toggle(
                                Icons.Outlined.Sync,
                                stringResource(R.string.webdav_auto_sync),
                                stringResource(R.string.webdav_auto_sync_desc),
                                s.webdavAutoSync,
                            ) { v ->
                                app.updateSettings(skipAutoSync = true) { it.copy(webdavAutoSync = v) }
                                if (v && s.webdavUrl.isNotBlank()) app.scheduleWebDavAutoSync(500L)
                            }
                            Item(
                                Icons.Outlined.Schedule,
                                stringResource(R.string.webdav_auto_sync_interval),
                                webdavIntervalLabel(s.webdavAutoSyncIntervalMin),
                                enabled = s.webdavAutoSync,
                            ) { dialog = "webdavInterval" }
                            Item(
                                Icons.Outlined.History,
                                stringResource(R.string.webdav_backup_retention),
                                stringResource(R.string.webdav_backup_retention_value, s.webdavBackupRetention),
                            ) { dialog = "webdavRetention" }
                        }

                        SectionTitle(stringResource(R.string.webdav_section_scope))
                        val sourceLabel = if (s.webdavSourceProfile == WebDavSync.SOURCE_ALL) {
                            stringResource(R.string.webdav_source_all)
                        } else {
                            webdavProfiles.firstOrNull { it.profileId == s.webdavSourceProfile }?.let {
                                stringResource(R.string.webdav_source_profile_item, it.deviceName, it.platform, it.deviceCount)
                            } ?: s.webdavSourceProfile
                        }
                        SettingsGroupCard {
                            Item(Icons.Outlined.Devices, stringResource(R.string.webdav_source_profile), sourceLabel) {
                                dialog = "webdavSource"
                            }
                            if (webdavBackups.isNotEmpty()) {
                                val versionLabel = webdavSelectedBackup?.let { sel ->
                                    webdavBackups.firstOrNull { it.fileName == sel }?.let { b ->
                                        stringResource(
                                            R.string.webdav_version_item,
                                            Messages.ago(ctx, b.createdAt),
                                            b.deviceName.ifBlank { b.platform.ifBlank { "—" } },
                                            b.profileCount,
                                        )
                                    }
                                } ?: stringResource(R.string.webdav_version_latest)
                                Item(Icons.Outlined.Restore, stringResource(R.string.webdav_restore_version), versionLabel) {
                                    dialog = "webdavBackupVersion"
                                }
                            }
                            CheckRow(
                                Icons.Outlined.Devices,
                                stringResource(R.string.webdav_sync_devices),
                                stringResource(R.string.webdav_sync_devices_desc),
                                s.webdavSyncDevices,
                            ) { v -> app.updateSettings(skipAutoSync = true) { it.copy(webdavSyncDevices = v) } }
                            if (!BuildConfig.LOCK_SERVERS) {
                                CheckRow(
                                    Icons.Outlined.Dns,
                                    stringResource(R.string.webdav_sync_server),
                                    stringResource(R.string.webdav_sync_server_desc),
                                    s.webdavSyncServer,
                                ) { v -> app.updateSettings(skipAutoSync = true) { it.copy(webdavSyncServer = v) } }
                            }
                            CheckRow(
                                Icons.Outlined.Tune,
                                stringResource(R.string.webdav_sync_settings),
                                stringResource(R.string.webdav_sync_settings_desc),
                                s.webdavSyncSettings,
                            ) { v -> app.updateSettings(skipAutoSync = true) { it.copy(webdavSyncSettings = v) } }
                        }

                        SectionTitle(stringResource(R.string.webdav_section_actions))
                        val lastText = if (s.webdavLastSyncAt > 0L) {
                            stringResource(R.string.webdav_last_sync, Messages.ago(ctx, s.webdavLastSyncAt))
                        } else {
                            stringResource(R.string.webdav_never_synced)
                        }
                        SettingsGroupCard {
                            Item(Icons.Outlined.CheckCircle, stringResource(R.string.webdav_test), lastText, enabled = !webdavBusy) {
                                if (s.webdavUrl.isBlank()) {
                                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.webdav_need_url)) }
                                    return@Item
                                }
                                webdavBusy = true
                                scope.launch {
                                    val res = withContext(Dispatchers.IO) {
                                        WebDavSync.ensureProfileId(app)
                                        WebDavSync.testConnection(app.settings.value)
                                    }
                                    webdavBusy = false
                                    res.onSuccess { r ->
                                        webdavProfiles = r.profiles
                                        webdavBackups = r.backups
                                        if (webdavSelectedBackup != null && r.backups.none { it.fileName == webdavSelectedBackup }) {
                                            webdavSelectedBackup = null
                                        }
                                        snackbar.showSnackbar(ctx.getString(R.string.webdav_test_ok, r.profiles.size, r.backups.size + 1))
                                    }.onFailure { e ->
                                        snackbar.showSnackbar(ctx.getString(R.string.webdav_failed, e.message ?: e.toString()))
                                    }
                                }
                            }
                            Item(Icons.Outlined.CloudUpload, stringResource(R.string.webdav_backup), enabled = !webdavBusy) {
                                if (s.webdavUrl.isBlank()) {
                                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.webdav_need_url)) }
                                    return@Item
                                }
                                webdavBusy = true
                                scope.launch {
                                    val res = withContext(Dispatchers.IO) { WebDavSync.backup(app) }
                                    webdavBusy = false
                                    res.onSuccess { r ->
                                        webdavProfiles = r.profiles
                                        webdavBackups = r.backups
                                        snackbar.showSnackbar(ctx.getString(R.string.webdav_backup_ok, r.backups.size + 1))
                                    }.onFailure { e ->
                                        snackbar.showSnackbar(ctx.getString(R.string.webdav_failed, e.message ?: e.toString()))
                                    }
                                }
                            }
                            Item(Icons.Outlined.CloudDownload, stringResource(R.string.webdav_restore), enabled = !webdavBusy) {
                                if (s.webdavUrl.isBlank()) {
                                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.webdav_need_url)) }
                                    return@Item
                                }
                                val syncSrv = !BuildConfig.LOCK_SERVERS && s.webdavSyncServer
                                if (!s.webdavSyncDevices && !syncSrv && !s.webdavSyncSettings) {
                                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.webdav_select_one_scope)) }
                                    return@Item
                                }
                                webdavBusy = true
                                scope.launch {
                                    val sel = WebDavSync.Selection(
                                        sourceProfile = s.webdavSourceProfile,
                                        syncDevices = s.webdavSyncDevices,
                                        syncServer = syncSrv,
                                        syncSettings = s.webdavSyncSettings,
                                        backupFile = webdavSelectedBackup,
                                    )
                                    val res = withContext(Dispatchers.IO) { WebDavSync.pullOrSync(app, sel, uploadAfterMerge = false) }
                                    webdavBusy = false
                                    res.onSuccess { r ->
                                        webdavProfiles = r.profiles
                                        webdavBackups = r.backups
                                        snackbar.showSnackbar(ctx.getString(R.string.webdav_restore_ok))
                                    }.onFailure { e ->
                                        snackbar.showSnackbar(ctx.getString(R.string.webdav_failed, e.message ?: e.toString()))
                                    }
                                }
                            }
                            Item(Icons.Outlined.CloudSync, stringResource(R.string.webdav_sync_now), enabled = !webdavBusy) {
                                if (s.webdavUrl.isBlank()) {
                                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.webdav_need_url)) }
                                    return@Item
                                }
                                val syncSrv = !BuildConfig.LOCK_SERVERS && s.webdavSyncServer
                                if (!s.webdavSyncDevices && !syncSrv && !s.webdavSyncSettings) {
                                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.webdav_select_one_scope)) }
                                    return@Item
                                }
                                webdavBusy = true
                                scope.launch {
                                    val sel = WebDavSync.Selection(s.webdavSourceProfile, s.webdavSyncDevices, syncSrv, s.webdavSyncSettings)
                                    val res = withContext(Dispatchers.IO) { WebDavSync.pullOrSync(app, sel, uploadAfterMerge = true) }
                                    webdavBusy = false
                                    res.onSuccess { r ->
                                        webdavProfiles = r.profiles
                                        webdavBackups = r.backups
                                        snackbar.showSnackbar(ctx.getString(R.string.webdav_sync_ok))
                                    }.onFailure { e ->
                                        snackbar.showSnackbar(ctx.getString(R.string.webdav_failed, e.message ?: e.toString()))
                                    }
                                }
                            }
                        }
                    }
                    }
                }
                SettingsCategory.INPUT -> {
                    SectionTitle(stringResource(R.string.cat_mouse_touch))
                    SettingsGroupCard {
                        Item(Icons.Outlined.Gesture, stringResource(R.string.touch_mode), touchModeName(s.touchMode)) { dialog = "mode" }
                        Item(Icons.Outlined.Speed, stringResource(R.string.trackpad_sensitivity), stringResource(R.string.percent, s.trackpadSensitivity)) { dialog = "trackpadSensitivity" }
                        Item(Icons.Outlined.TouchApp, stringResource(R.string.touch_scroll_speed), stringResource(R.string.percent, s.touchScrollSpeed)) { dialog = "touchScrollSpeed" }
                        Item(Icons.Outlined.Speed, stringResource(R.string.wheel_speed), stringResource(R.string.percent, s.wheelSpeed)) { dialog = "wheelSpeed" }
                    }

                    SectionTitle(stringResource(R.string.cat_keyboard))
                    SettingsGroupCard {
                        Toggle(
                            Icons.Outlined.KeyboardAlt,
                            stringResource(R.string.auto_show_keyboard),
                            stringResource(R.string.auto_show_keyboard_desc),
                            s.autoShowKeyboard,
                        ) { v ->
                            app.updateSettings { it.copy(autoShowKeyboard = v) }
                        }
                        AutoKeyboardChoice(s) { update -> app.updateSettings(update) }
                        Toggle(
                            Icons.Outlined.Keyboard,
                            stringResource(R.string.external_keyboard_to_remote),
                            stringResource(
                                if (s.externalKeyboardToRemote) R.string.external_keyboard_to_remote_on
                                else R.string.external_keyboard_to_remote_off,
                            ),
                            s.externalKeyboardToRemote,
                        ) { v ->
                            app.updateSettings { it.copy(externalKeyboardToRemote = v) }
                        }
                        Toggle(
                            Icons.Outlined.Mouse,
                            stringResource(R.string.external_pointer_to_remote),
                            stringResource(
                                if (s.externalPointerToRemote) R.string.external_pointer_to_remote_on
                                else R.string.external_pointer_to_remote_off,
                            ),
                            s.externalPointerToRemote,
                        ) { v ->
                            app.updateSettings { it.copy(externalPointerToRemote = v) }
                        }
                        Toggle(Icons.Outlined.Navigation, stringResource(R.string.nav_keys), stringResource(R.string.nav_keys_desc), s.navKeys) { v ->
                            app.updateSettings { it.copy(navKeys = v) }
                        }
                    }

                    ProSectionHeader(
                        expanded = proTouchExpanded,
                        onToggle = { proTouchExpanded = !proTouchExpanded },
                    )
                    if (proTouchExpanded) {
                        SettingsGroupCard {
                            Toggle(Icons.Outlined.NearMe, stringResource(R.string.local_cursor), stringResource(R.string.local_cursor_desc), s.localCursor) { v ->
                                app.updateSettings { it.copy(localCursor = v) }
                            }
                        }
                        SectionTitle(stringResource(R.string.trackpad_section))
                        SettingsGroupCard {
                            Toggle(Icons.Outlined.PanTool, stringResource(R.string.three_finger_drag), stringResource(R.string.three_finger_drag_desc), s.threeFingerDrag) { v ->
                                app.updateSettings { it.copy(threeFingerDrag = v) }
                            }
                            Toggle(Icons.Outlined.Gesture, stringResource(R.string.two_finger_swipe_nav), stringResource(R.string.two_finger_swipe_nav_desc), s.twoFingerSwipeNav) { v ->
                                app.updateSettings { it.copy(twoFingerSwipeNav = v) }
                            }
                            Toggle(Icons.Outlined.ZoomIn, stringResource(R.string.pinch_remote_zoom), stringResource(R.string.pinch_remote_zoom_desc), s.pinchRemoteZoom) { v ->
                                app.updateSettings { it.copy(pinchRemoteZoom = v) }
                            }
                            Toggle(Icons.Outlined.Lock, stringResource(R.string.dual_edge_pin), stringResource(R.string.dual_edge_pin_desc), s.dualEdgePin) { v ->
                                app.updateSettings { it.copy(dualEdgePin = v) }
                            }
                        }
                        SectionTitle(stringResource(R.string.scroll_section_mouse))
                        SettingsGroupCard {
                            Item(Icons.Outlined.Tune, stringResource(R.string.wheel_mode), wheelModeName(s.wheelMode)) { dialog = "wheelMode" }
                            Toggle(Icons.Outlined.Waves, stringResource(R.string.smooth_wheel), stringResource(R.string.smooth_wheel_desc), s.smoothWheel) { v ->
                                app.updateSettings { it.copy(smoothWheel = v) }
                            }
                            Toggle(Icons.Outlined.SwapVert, stringResource(R.string.reverse_wheel), stringResource(R.string.reverse_wheel_desc), s.reverseWheel) { v ->
                                app.updateSettings { it.copy(reverseWheel = v) }
                            }
                        }
                        SectionTitle(stringResource(R.string.scroll_section_touch))
                        SettingsGroupCard {
                            Toggle(Icons.Outlined.SwipeVertical, stringResource(R.string.touch_scroll_fling), stringResource(R.string.touch_scroll_fling_desc), s.touchScrollFling) { v ->
                                app.updateSettings { it.copy(touchScrollFling = v) }
                            }
                        }
                        SectionTitle(stringResource(R.string.key_remap_section))
                        SettingsGroupCard {
                            KeyRemapSection(
                                settings = s,
                                onUpdate = { app.updateSettings(it) },
                                horizontalPadding = 16,
                            )
                        }
                    }
                }
                SettingsCategory.CONNECTION -> {
                    if (!BuildConfig.LOCK_SERVERS) {
                        SectionTitle(stringResource(R.string.settings_server))
                        SettingsGroupCard {
                            Item(
                                Icons.Outlined.Dns,
                                stringResource(R.string.server_address),
                                "${s.server.ifBlank { "—" }} · ${Messages.server(ctx, server)}",
                            ) { dialog = "server" }
                            val learned = s.learnedFp
                            Item(
                                Icons.Outlined.VerifiedUser,
                                stringResource(R.string.server_fingerprint),
                                when {
                                    s.fingerprint.isNotBlank() -> s.fingerprint
                                    learned != null -> stringResource(R.string.fingerprint_learned, learned.take(16))
                                    else -> stringResource(R.string.fingerprint_none)
                                },
                            ) { dialog = "fingerprint" }
                            Item(
                                Icons.Outlined.QrCode2,
                                stringResource(R.string.qr_server_share),
                                enabled = s.server.isNotBlank(),
                            ) { dialog = "serverQrShare" }
                            Item(
                                Icons.Outlined.QrCodeScanner,
                                stringResource(R.string.qr_server_import),
                            ) { dialog = "serverQrImport" }
                        }
                    }

                    SectionTitle(stringResource(R.string.settings_this_device))
                    SettingsGroupCard {
                        Item(Icons.Outlined.Smartphone, stringResource(R.string.device_name), app.settings.deviceName()) { dialog = "name" }
                        if (!host.running) {
                            val saved = host.code ?: app.hostCodes.load()?.code?.toString()
                            Item(
                                Icons.Outlined.Refresh,
                                stringResource(R.string.share_new_code),
                                if (saved != null) stringResource(R.string.settings_current_code, Code.format(saved)) else stringResource(R.string.settings_no_code),
                                enabled = saved != null,
                            ) { dialog = "newCode" }
                            if (paired > 0) {
                                Item(
                                    Icons.Outlined.Devices,
                                    stringResource(R.string.settings_paired),
                                    pluralStringResource(R.plurals.settings_paired_count, paired, paired),
                                ) { dialog = "forgetPaired" }
                            }
                        }
                    }
                }
                SettingsCategory.ABOUT -> {
                    SectionTitle(stringResource(R.string.settings_data))
                    SettingsGroupCard {
                        Item(
                            Icons.Outlined.DeleteSweep,
                            stringResource(R.string.settings_clear_transfer_history),
                            stringResource(R.string.settings_clear_transfer_history_desc, transferHistory.size),
                            enabled = transferHistory.isNotEmpty(),
                        ) {
                            TransferHistory.clear()
                            scope.launch { snackbar.showSnackbar(ctx.getString(R.string.transfer_history_cleared)) }
                        }
                        Item(
                            Icons.Outlined.DeleteSweep,
                            stringResource(R.string.clear_devices),
                            stringResource(R.string.clear_devices_desc, devices.size),
                            enabled = devices.isNotEmpty(),
                        ) { dialog = "clear" }
                    }
                    Text(
                        stringResource(R.string.data_note),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp),
                    )

                    SectionTitle(stringResource(R.string.settings_about))
                    SettingsGroupCard {
                        Item(Icons.Outlined.Info, stringResource(R.string.version), stringResource(R.string.version_value, BuildConfig.VERSION_NAME, Native.protocolVersion()))
                        if (app.updater.enabled) {
                            UpdateItems(update, s.updateChannel, s.checkUpdates, onChannel = { dialog = "updateChannel" }) { v ->
                                app.updateSettings { it.copy(checkUpdates = v) }
                            }
                        }
                        Item(
                            Icons.Outlined.BugReport,
                            stringResource(R.string.crash_log),
                            if (crashes.count == 0) {
                                stringResource(R.string.crash_log_none)
                            } else {
                                pluralStringResource(R.plurals.crash_log_count, crashes.count, crashes.count, Messages.ago(ctx, crashes.latest))
                            },
                            enabled = crashes.count > 0,
                        ) { dialog = "crashLog" }
                    }
                }
            }
        }
        Spacer(Modifier.height(8.dp))
    }
    }
    }

    when (dialog) {
        "server" -> EditTextDialog(
            title = stringResource(R.string.server_address),
            initial = s.server,
            placeholder = "relay.example.com:4433",
            supporting = stringResource(R.string.server_address_hint),
            keyboardType = KeyboardType.Uri,
            validate = { v -> if (validServer(v)) null else ctx.getString(R.string.server_address_invalid) },
            onDismiss = { dialog = null },
            onSave = { v ->
                dialog = null
                app.updateSettings { it.copy(server = v.trim()) }
            },
        )
        "fingerprint" -> EditTextDialog(
            title = stringResource(R.string.server_fingerprint),
            initial = s.fingerprint,
            placeholder = "3A:5F:…",
            supporting = stringResource(R.string.fingerprint_hint),
            singleLine = false,
            validate = { v -> Native.checkFingerprint(v)?.let { ctx.getString(R.string.fingerprint_invalid) } },
            onDismiss = { dialog = null },
            onSave = { v ->
                dialog = null
                // 第一次连接时记下的指纹也不要了：填了指纹就用填的，清空了就下次连接时重新记
                app.updateSettings { it.copy(fingerprint = v.trim(), trustedServer = "", trustedFp = "") }
            },
        )
        "name" -> EditTextDialog(
            title = stringResource(R.string.device_name),
            initial = s.deviceName,
            placeholder = app.settings.deviceName(),
            supporting = stringResource(R.string.device_name_hint),
            onDismiss = { dialog = null },
            onSave = { v ->
                dialog = null
                app.updateSettings { it.copy(deviceName = v.trim()) }
            },
        )
        "webdavUrl" -> EditTextDialog(
            title = stringResource(R.string.webdav_url),
            initial = s.webdavUrl,
            placeholder = "https://dav.jianguoyun.com/dav/Airhand/",
            supporting = stringResource(R.string.webdav_url_hint),
            keyboardType = KeyboardType.Uri,
            onDismiss = { dialog = null },
            onSave = { v ->
                dialog = null
                app.updateSettings(skipAutoSync = true) { it.copy(webdavUrl = v.trim()) }
            },
        )
        "webdavUser" -> EditTextDialog(
            title = stringResource(R.string.webdav_user),
            initial = s.webdavUser,
            placeholder = "user@example.com",
            supporting = stringResource(R.string.webdav_user_hint),
            onDismiss = { dialog = null },
            onSave = { v ->
                dialog = null
                app.updateSettings(skipAutoSync = true) { it.copy(webdavUser = v.trim()) }
            },
        )
        "webdavPassword" -> EditTextDialog(
            title = stringResource(R.string.webdav_password),
            initial = s.webdavPassword,
            placeholder = "",
            supporting = stringResource(R.string.webdav_password_hint),
            keyboardType = KeyboardType.Password,
            onDismiss = { dialog = null },
            onSave = { v ->
                dialog = null
                app.updateSettings(skipAutoSync = true) { it.copy(webdavPassword = v) }
            },
        )
        "webdavRemoteFile" -> EditTextDialog(
            title = stringResource(R.string.webdav_remote_file),
            initial = s.webdavRemoteFile.ifBlank { WebDavSync.DEFAULT_REMOTE_FILE },
            placeholder = WebDavSync.DEFAULT_REMOTE_FILE,
            supporting = stringResource(R.string.webdav_remote_file_hint),
            onDismiss = { dialog = null },
            onSave = { v ->
                dialog = null
                val name = v.trim().ifBlank { WebDavSync.DEFAULT_REMOTE_FILE }
                app.updateSettings(skipAutoSync = true) { it.copy(webdavRemoteFile = name) }
            },
        )
        "scandropUrl" -> EditTextDialog(
            title = stringResource(R.string.qr_scandrop_url),
            initial = s.scandropUrl,
            placeholder = "https://drop.example.com/",
            supporting = stringResource(R.string.qr_scandrop_url_hint),
            keyboardType = KeyboardType.Uri,
            onDismiss = { dialog = null },
            onSave = { v ->
                dialog = null
                val parsed = QrInvite.parse(v)
                val clean = if (parsed is AirhandInvite.ScanDropServer) parsed.url else v.trim()
                app.updateSettings(skipAutoSync = true) { it.copy(scandropUrl = clean) }
            },
        )
        "serverQrShare" -> {
            val uri = runCatching {
                QrInvite.formatServer(s.server, s.fingerprint.ifBlank { s.learnedFp.orEmpty() }, null)
            }.getOrNull()
            if (uri != null) {
                QrShareDialog(
                    title = stringResource(R.string.qr_server_title),
                    subtitle = stringResource(R.string.qr_server_subtitle),
                    uri = uri,
                    onDismiss = { dialog = null },
                )
            } else {
                dialog = null
            }
        }
        "serverQrImport" -> QrImportDialog(
            title = stringResource(R.string.qr_server_import),
            hint = stringResource(R.string.qr_server_subtitle),
            placeholder = "airhand://server?addr=relay.example.com:4433",
            onImport = { raw ->
                val inv = QrInvite.parse(raw)
                if (inv is AirhandInvite.Server) {
                    app.updateSettings {
                        it.copy(server = inv.addr, fingerprint = inv.fp, trustedServer = "", trustedFp = "")
                    }
                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.qr_server_imported)) }
                    null
                } else {
                    ctx.getString(R.string.qr_invalid)
                }
            },
            onDismiss = { dialog = null },
        )
        "webdavQrShare" -> {
            val uri = runCatching {
                QrInvite.formatWebDav(s.webdavUrl, s.webdavUser, s.webdavPassword, s.webdavRemoteFile)
            }.getOrNull()
            if (uri != null) {
                QrShareDialog(
                    title = stringResource(R.string.qr_webdav_title),
                    subtitle = stringResource(R.string.qr_webdav_subtitle),
                    uri = uri,
                    warning = stringResource(R.string.qr_webdav_warning),
                    onDismiss = { dialog = null },
                )
            } else {
                dialog = null
            }
        }
        "webdavQrImport" -> QrImportDialog(
            title = stringResource(R.string.qr_webdav_import),
            hint = stringResource(R.string.qr_webdav_subtitle),
            placeholder = "airhand://webdav?url=...",
            onImport = { raw ->
                val inv = QrInvite.parse(raw)
                if (inv is AirhandInvite.WebDav) {
                    app.updateSettings(skipAutoSync = true) {
                        it.copy(
                            webdavUrl = inv.url,
                            webdavUser = inv.username ?: it.webdavUser,
                            webdavPassword = inv.password ?: it.webdavPassword,
                            webdavRemoteFile = inv.remoteFile ?: it.webdavRemoteFile,
                        )
                    }
                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.qr_webdav_imported)) }
                    null
                } else {
                    ctx.getString(R.string.qr_invalid)
                }
            },
            onDismiss = { dialog = null },
        )
        "scandropQrShare" -> {
            val uri = runCatching { QrInvite.formatScanDropServer(s.scandropUrl) }.getOrNull()
            if (uri != null) {
                QrShareDialog(
                    title = stringResource(R.string.qr_scandrop_title),
                    subtitle = stringResource(R.string.qr_scandrop_subtitle),
                    uri = uri,
                    onDismiss = { dialog = null },
                )
            } else {
                dialog = null
            }
        }
        "scandropQrImport" -> QrImportDialog(
            title = stringResource(R.string.qr_scandrop_import),
            hint = stringResource(R.string.qr_scandrop_subtitle),
            placeholder = "airhand://scandrop?url=...",
            onImport = { raw ->
                val inv = QrInvite.parse(raw)
                when (inv) {
                    is AirhandInvite.ScanDropServer, is AirhandInvite.ScanDropRoom -> onScannedInvite(inv)
                    else -> ctx.getString(R.string.qr_invalid)
                }
            },
            onDismiss = { dialog = null },
        )
        "quickTransferTarget" -> {
            val options = listOf("") + devices.map { it.code }
            val selected = if (devices.any { it.code == s.quickTransferTargetCode }) s.quickTransferTargetCode else ""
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
                onDismiss = { dialog = null },
                onSelect = { code ->
                    dialog = null
                    app.updateSettings { it.copy(quickTransferTargetCode = code) }
                },
            )
        }
        "webdavSource" -> {
            val options = buildList<Pair<String, String>> {
                add(WebDavSync.SOURCE_ALL to stringResource(R.string.webdav_source_all))
                webdavProfiles.forEach { p ->
                    add(p.profileId to stringResource(R.string.webdav_source_profile_item, p.deviceName, p.platform, p.deviceCount))
                }
            }
            ChoiceDialog(
                title = stringResource(R.string.webdav_source_profile),
                options = options.map { it.first },
                selected = s.webdavSourceProfile,
                label = { id -> Text(options.firstOrNull { it.first == id }?.second ?: id) },
                onDismiss = { dialog = null },
                onSelect = { id ->
                    dialog = null
                    app.updateSettings(skipAutoSync = true) { it.copy(webdavSourceProfile = id) }
                },
            )
        }
        "webdavInterval" -> {
            val intervals = listOf(0, 5, 15, 30, 60, 360, 1440)
            ChoiceDialog(
                title = stringResource(R.string.webdav_auto_sync_interval),
                options = intervals,
                selected = s.webdavAutoSyncIntervalMin,
                label = { min -> Text(webdavIntervalLabel(min)) },
                onDismiss = { dialog = null },
                onSelect = { min ->
                    dialog = null
                    app.updateSettings(skipAutoSync = true) { it.copy(webdavAutoSyncIntervalMin = min) }
                },
            )
        }
        "webdavRetention" -> EditTextDialog(
            title = stringResource(R.string.webdav_backup_retention),
            initial = s.webdavBackupRetention.toString(),
            placeholder = WebDavSync.DEFAULT_BACKUP_RETENTION.toString(),
            supporting = stringResource(R.string.webdav_backup_retention_hint),
            keyboardType = KeyboardType.Number,
            validate = { v ->
                val n = v.trim().toIntOrNull()
                if (n != null && n in WebDavSync.MIN_BACKUP_RETENTION..WebDavSync.MAX_BACKUP_RETENTION) {
                    null
                } else {
                    ctx.getString(R.string.webdav_backup_retention_invalid)
                }
            },
            onDismiss = { dialog = null },
            onSave = { v ->
                dialog = null
                val n = v.trim().toIntOrNull()
                    ?.coerceIn(WebDavSync.MIN_BACKUP_RETENTION, WebDavSync.MAX_BACKUP_RETENTION)
                    ?: WebDavSync.DEFAULT_BACKUP_RETENTION
                app.updateSettings(skipAutoSync = true) { it.copy(webdavBackupRetention = n) }
            },
        )
        "webdavBackupVersion" -> {
            val latestKey = ""
            val options = buildList<Pair<String, String>> {
                add(latestKey to stringResource(R.string.webdav_version_latest))
                webdavBackups.forEach { b ->
                    add(
                        b.fileName to stringResource(
                            R.string.webdav_version_item,
                            Messages.ago(ctx, b.createdAt),
                            b.deviceName.ifBlank { b.platform.ifBlank { "—" } },
                            b.profileCount,
                        ),
                    )
                }
            }
            ChoiceDialog(
                title = stringResource(R.string.webdav_restore_version),
                options = options.map { it.first },
                selected = webdavSelectedBackup ?: latestKey,
                label = { k -> Text(options.firstOrNull { it.first == k }?.second ?: k) },
                onDismiss = { dialog = null },
                onSelect = { k ->
                    dialog = null
                    webdavSelectedBackup = k.takeIf { it.isNotEmpty() }
                },
            )
        }
        "newCode" -> ConfirmDialog(
            title = stringResource(R.string.share_new_code_title),
            text = stringResource(R.string.share_new_code_text),
            confirm = stringResource(R.string.share_new_code),
            onDismiss = { dialog = null },
            onConfirm = {
                dialog = null
                if (host.running) {
                    HostService.newCode()
                } else {
                    // 没在共享：忘掉保存的控制码，下次共享时服务器分配新的（旧的绑定 180 天不用会被清理）；
                    // 配对也全部重来（和共享时更换控制码一样）：新的配对码，配对过的都忘掉
                    app.hostCodes.save(null)
                    app.pairing.save(null)
                    HostState.update { it.copy(code = null) }
                    scope.launch { snackbar.showSnackbar(ctx.getString(R.string.settings_code_reset)) }
                }
            },
        )
        "forgetPaired" -> ConfirmDialog(
            title = stringResource(R.string.share_forget_paired_title),
            text = stringResource(R.string.share_forget_paired_text),
            confirm = stringResource(R.string.forget),
            destructive = true,
            onDismiss = { dialog = null },
            onConfirm = {
                dialog = null
                app.forgetPaired()
            },
        )
        "floatOpacity" -> PercentSliderDialog(
            title = stringResource(R.string.floating_handle_opacity),
            initial = s.floatingHandleOpacity,
            min = Settings.FLOAT_OPACITY_MIN,
            max = Settings.FLOAT_OPACITY_MAX,
            step = Settings.FLOAT_OPACITY_STEP,
            onDismiss = { dialog = null },
            onSave = { p ->
                dialog = null
                app.updateSettings { it.copy(floatingHandleOpacity = p) }
            },
        )
        "themeMode" -> ChoiceDialog(
            title = stringResource(R.string.theme_mode),
            options = ThemeMode.entries,
            selected = s.themeMode,
            label = { m -> Text(themeModeName(m)) },
            onDismiss = { dialog = null },
            onSelect = { m ->
                dialog = null
                app.updateSettings { it.copy(themeMode = m) }
            },
        )
        "menuStyle" -> ChoiceDialog(
            title = stringResource(R.string.session_menu_style),
            options = SessionMenuStyle.entries,
            selected = s.sessionMenuStyle,
            label = { m ->
                Text(
                    stringResource(
                        if (m == SessionMenuStyle.FLOATING) R.string.session_menu_style_floating
                        else R.string.session_menu_style_sheet,
                    ),
                )
            },
            onDismiss = { dialog = null },
            onSelect = { m ->
                dialog = null
                app.updateSettings { it.copy(sessionMenuStyle = m) }
            },
        )
        "preset" -> {
            var selected by remember(s.preset) { mutableStateOf(Preset.of(s.preset)) }
            AlertDialog(
                onDismissRequest = { dialog = null },
                title = { Text(stringResource(R.string.default_quality)) },
                text = {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        QualityDeck(selected, s.codec, simpleMode = !s.advancedMode) { selected = it }
                        Text(presetDesc(selected), style = MaterialTheme.typography.bodySmall)
                    }
                },
                confirmButton = {
                    TextButton(onClick = {
                        app.updateSettings { it.copy(preset = selected.id) }
                        dialog = null
                    }) { Text(stringResource(R.string.save)) }
                },
                dismissButton = {
                    TextButton(onClick = { dialog = null }) { Text(stringResource(R.string.cancel)) }
                },
            )
        }
        "mode" -> ChoiceDialog(
            title = stringResource(R.string.touch_mode),
            options = TouchMode.entries,
            selected = s.touchMode,
            label = { m ->
                Column {
                    Text(touchModeName(m))
                    Text(touchModeDesc(m), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            },
            onDismiss = { dialog = null },
            onSelect = { m ->
                dialog = null
                app.updateSettings { it.copy(touchMode = m) }
            },
        )
        "wheelSpeed" -> PercentSliderDialog(
            title = stringResource(R.string.wheel_speed),
            initial = s.wheelSpeed,
            min = Settings.WHEEL_SPEED_MIN,
            max = Settings.WHEEL_SPEED_MAX,
            step = Settings.WHEEL_SPEED_STEP,
            onDismiss = { dialog = null },
            onSave = { p ->
                dialog = null
                app.updateSettings { it.copy(wheelSpeed = p) }
            },
        )
        "wheelMode" -> ChoiceDialog(
            title = stringResource(R.string.wheel_mode),
            options = WheelMode.entries,
            selected = s.wheelMode,
            label = { m ->
                Column {
                    Text(wheelModeName(m))
                    Text(wheelModeDesc(m), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            },
            onDismiss = { dialog = null },
            onSelect = { m ->
                dialog = null
                app.updateSettings { it.copy(wheelMode = m) }
            },
        )
        "trackpadSensitivity" -> PercentSliderDialog(
            title = stringResource(R.string.trackpad_sensitivity),
            initial = s.trackpadSensitivity,
            min = Settings.TRACKPAD_SENS_MIN,
            max = Settings.TRACKPAD_SENS_MAX,
            step = Settings.TRACKPAD_SENS_STEP,
            onDismiss = { dialog = null },
            onSave = { p ->
                dialog = null
                app.updateSettings { it.copy(trackpadSensitivity = p) }
            },
        )
        "touchScrollSpeed" -> PercentSliderDialog(
            title = stringResource(R.string.touch_scroll_speed),
            initial = s.touchScrollSpeed,
            min = Settings.TOUCH_SCROLL_MIN,
            max = Gestures.maxScrollPercent(LocalDensity.current.density, Settings.TOUCH_SCROLL_STEP),
            step = Settings.TOUCH_SCROLL_STEP,
            onDismiss = { dialog = null },
            onSave = { p ->
                dialog = null
                app.updateSettings { it.copy(touchScrollSpeed = p) }
            },
        )
        "updateChannel" -> ChoiceDialog(
            title = stringResource(R.string.update_channel),
            options = UpdateChannel.entries,
            selected = s.updateChannel,
            label = { c ->
                Column {
                    Text(updateChannelName(c))
                    Text(
                        stringResource(if (c == UpdateChannel.STABLE) R.string.update_channel_stable_desc else R.string.update_channel_prerelease_desc),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            },
            onDismiss = { dialog = null },
            onSelect = { c ->
                dialog = null
                app.updateSettings { it.copy(updateChannel = c) }
            },
        )
        "crashLog" -> CrashLogDialog(
            onDismiss = { dialog = null },
            onCopy = { text ->
                dialog = null
                app.clipboard.write(text, "AirHand crash log")
                scope.launch { snackbar.showSnackbar(ctx.getString(R.string.copied)) }
            },
            onShare = { text ->
                dialog = null
                val send = Intent(Intent.ACTION_SEND)
                    .setType("text/plain")
                    .putExtra(Intent.EXTRA_SUBJECT, "AirHand crash log")
                    .putExtra(Intent.EXTRA_TEXT, text)
                runCatching { ctx.startActivity(Intent.createChooser(send, null)) }
            },
            onClear = {
                dialog = null
                scope.launch {
                    withContext(Dispatchers.IO) { CrashLog.clear() }
                    snackbar.showSnackbar(ctx.getString(R.string.crash_log_cleared))
                }
            },
        )
        "clear" -> ConfirmDialog(
            title = stringResource(R.string.clear_devices),
            text = stringResource(R.string.clear_devices_confirm),
            confirm = stringResource(R.string.clear),
            destructive = true,
            onDismiss = { dialog = null },
            onConfirm = {
                dialog = null
                app.devices.clear()
            },
        )
        "shareConfig" -> ShareConfigDialog(
            settings = s,
            onDismiss = { dialog = null },
            onCopy = { text ->
                app.clipboard.write(text, "AirHand config")
                scope.launch { snackbar.showSnackbar(ctx.getString(R.string.share_cfg_exported)) }
            },
            onImport = { payload ->
                dialog = null
                app.updateSettings { ShareConfig.applyTo(it, payload) }
                scope.launch { snackbar.showSnackbar(ctx.getString(R.string.share_cfg_imported)) }
            },
        )
    }
}

/**
 * 崩溃日志：说明记了什么、内容预览（复制之前看得到里面有什么），复制 / 分享 / 清除。
 * 复制、分享的是全部（[CrashLog.export]，不超过 GitHub 一条评论的长度）
 */
@Composable
private fun ProSectionHeader(expanded: Boolean, onToggle: () -> Unit) {
    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 10.dp)
            .clip(RoundedCornerShape(14.dp))
            .clickable(onClick = onToggle),
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = cardBorder(),
    ) {
        Row(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(
                Icons.Outlined.Tune,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.primary,
            )
            Column(Modifier.weight(1f)) {
                Text(
                    stringResource(R.string.pro_settings_title),
                    style = MaterialTheme.typography.titleSmall,
                )
                Text(
                    stringResource(R.string.pro_settings_desc),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Icon(
                if (expanded) Icons.Outlined.ExpandLess else Icons.Outlined.ExpandMore,
                contentDescription = stringResource(if (expanded) R.string.pro_settings_collapse else R.string.pro_settings_expand),
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun ShareConfigDialog(
    settings: Settings,
    onDismiss: () -> Unit,
    onCopy: (String) -> Unit,
    onImport: (ShareConfig.Payload) -> Unit,
) {
    var raw by remember { mutableStateOf("") }
    val decoded = remember(raw) {
        if (raw.isBlank()) null else ShareConfig.decode(raw)
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.share_cfg_title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    stringResource(R.string.share_cfg_safe_note),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                FilledTonalButton(
                    onClick = { onCopy(ShareConfig.exportFrom(settings)) },
                    shape = RoundedCornerShape(16.dp),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(stringResource(R.string.share_cfg_export_copy))
                }
                OutlinedTextField(
                    value = raw,
                    onValueChange = { raw = it },
                    label = { Text(stringResource(R.string.share_cfg_import_label)) },
                    minLines = 3,
                    maxLines = 5,
                    modifier = Modifier.fillMaxWidth(),
                )
                when (val r = decoded) {
                    is ShareConfig.Result.Err -> Text(
                        r.message,
                        color = MaterialTheme.colorScheme.error,
                        style = MaterialTheme.typography.bodySmall,
                    )
                    is ShareConfig.Result.Ok -> {
                        val summary = buildList {
                            r.payload.activeServer?.let { add(it) }
                            if (r.payload.prefs != null) add("通用画质/触控偏好")
                        }.joinToString(" · ")
                        Text(
                            stringResource(R.string.share_cfg_preview, summary),
                            color = MaterialTheme.colorScheme.primary,
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                    null -> Unit
                }
            }
        },
        confirmButton = {
            Button(
                onClick = {
                    val ok = decoded as? ShareConfig.Result.Ok ?: return@Button
                    onImport(ok.payload)
                },
                enabled = decoded is ShareConfig.Result.Ok,
            ) {
                Text(stringResource(R.string.share_cfg_import_btn))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.close)) }
        },
    )
}

@Composable
private fun CrashLogDialog(onDismiss: () -> Unit, onCopy: (String) -> Unit, onShare: (String) -> Unit, onClear: () -> Unit) {
    val text by produceState<String?>(null) { value = withContext(Dispatchers.IO) { CrashLog.export() } }
    val ready = !text.isNullOrEmpty()
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.crash_log)) },
        text = {
            Column {
                Text(stringResource(R.string.crash_log_text), style = MaterialTheme.typography.bodyMedium)
                Spacer(Modifier.height(12.dp))
                Surface(shape = RoundedCornerShape(8.dp), color = MaterialTheme.colorScheme.surfaceContainerHighest) {
                    Text(
                        text?.take(CRASH_PREVIEW_CHARS) ?: "…",
                        fontFamily = Mono,
                        fontSize = 11.sp,
                        lineHeight = 14.sp,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 220.dp)
                            .verticalScroll(rememberScrollState())
                            .padding(8.dp),
                    )
                }
            }
        },
        confirmButton = {
            Row {
                TextButton(onClick = { text?.let(onShare) }, enabled = ready) { Text(stringResource(R.string.share)) }
                TextButton(onClick = { text?.let(onCopy) }, enabled = ready) { Text(stringResource(R.string.copy)) }
            }
        },
        dismissButton = {
            TextButton(onClick = onClear) { Text(stringResource(R.string.clear), color = MaterialTheme.colorScheme.error) }
        },
    )
}

/**
 * 自动更新（关于页里，见 core/Update.kt）：现在怎么样（点一下检查 / 更新 / 重试 / 继续安装）、更新说明、更新通道、自动检查
 */
@Composable
private fun UpdateItems(
    state: UpdateState,
    channel: UpdateChannel,
    auto: Boolean,
    onChannel: () -> Unit,
    onAuto: (Boolean) -> Unit,
) {
    val ctx = LocalContext.current
    val updater = AirhandApp.instance.updater
    val release = state.release
    val manual = !updater.canInstall || (state is UpdateState.Failed && state.problem == UpdateProblem.Conflict)
    val title = when {
        state is UpdateState.Installing -> stringResource(R.string.update_continue)
        state is UpdateState.AwaitingPermission -> stringResource(R.string.update_allow_install)
        state is UpdateState.Downloading -> stringResource(R.string.update_title)
        release != null && manual -> stringResource(R.string.update_download, release.version)
        release != null -> stringResource(R.string.update_install, release.version)
        else -> stringResource(R.string.update_check)
    }
    val retry = stringResource(R.string.update_retry)
    val status = Messages.update(ctx, state) + if (state is UpdateState.Failed) " · $retry" else ""
    Item(
        Icons.Outlined.SystemUpdate,
        title,
        status,
        enabled = if (state is UpdateState.Installing) state.confirmation != null else !state.busy,
        warn = state is UpdateState.Failed,
    ) {
        if (release != null || state is UpdateState.Installing) updater.install(ctx) else updater.check()
    }
    if (release != null) {
        Item(Icons.Outlined.Description, stringResource(R.string.update_notes), stringResource(R.string.update_notes_desc)) { updater.openPage(ctx) }
    }
    Item(Icons.Outlined.NewReleases, stringResource(R.string.update_channel), updateChannelName(channel), onClick = onChannel)
    Toggle(Icons.Outlined.Update, stringResource(R.string.update_auto), stringResource(R.string.update_auto_desc), auto, onAuto)
    val note = when {
        !updater.canInstall -> R.string.update_debug_note
        release != null -> R.string.update_restart_note
        else -> null
    }
    if (note != null) {
        Text(
            stringResource(note),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(start = 52.dp, end = 18.dp, top = 2.dp, bottom = 8.dp),
        )
    }
}

@Composable
fun updateChannelName(c: UpdateChannel): String = stringResource(
    when (c) {
        UpdateChannel.STABLE -> R.string.update_channel_stable
        UpdateChannel.PRERELEASE -> R.string.update_channel_prerelease
    },
)

@Composable
private fun webdavIntervalLabel(min: Int): String = when (min) {
    0 -> stringResource(R.string.webdav_interval_change_only)
    5 -> stringResource(R.string.webdav_interval_5m)
    15 -> stringResource(R.string.webdav_interval_15m)
    30 -> stringResource(R.string.webdav_interval_30m)
    60 -> stringResource(R.string.webdav_interval_1h)
    360 -> stringResource(R.string.webdav_interval_6h)
    1440 -> stringResource(R.string.webdav_interval_24h)
    else -> stringResource(R.string.webdav_interval_custom_min, min)
}

/** 预览只显示开头这么多（长文本放进 Text 里会卡），复制、分享的是全部 */
private const val CRASH_PREVIEW_CHARS = 8_000

/** `host:port`，端口 1–65535（IPv6 写成 `[::1]:4433`） */
fun validServer(v: String): Boolean {
    val s = v.trim()
    val i = s.lastIndexOf(':')
    if (i <= 0 || i == s.length - 1) return false
    val host = s.substring(0, i)
    val port = s.substring(i + 1).toIntOrNull() ?: return false
    if (port !in 1..65535) return false
    if (host.any { it.isWhitespace() }) return false
    return host.startsWith("[") == host.endsWith("]") && (host.startsWith("[") || !host.contains(':'))
}

@Composable
private fun SettingsBentoTile(
    icon: ImageVector,
    title: String,
    summary: String,
    accent: Color = MaterialTheme.colorScheme.primary,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Surface(
        onClick = onClick,
        modifier = modifier.heightIn(min = 114.dp),
        shape = RoundedCornerShape(22.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        shadowElevation = if (MaterialTheme.colorScheme.background.red < 0.5f) 0.dp else 1.dp,
        border = cardBorder(alpha = 0.34f),
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Box(
                Modifier
                    .size(38.dp)
                    .clip(RoundedCornerShape(13.dp))
                    .background(accent.copy(alpha = 0.13f)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(icon, null, tint = accent, modifier = Modifier.size(19.dp))
            }
            Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                Text(
                    title,
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    summary,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun CategoryRow(
    icon: ImageVector,
    title: String,
    summary: String,
    accent: Color = MaterialTheme.colorScheme.primary,
    onClick: () -> Unit,
) {
    val badgeShape = RoundedCornerShape(14.dp)
    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 5.dp),
        shape = RoundedCornerShape(22.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        shadowElevation = if (MaterialTheme.colorScheme.background.red < 0.5f) 0.dp else 1.dp,
        border = cardBorder(alpha = 0.32f),
    ) {
        ListItem(
            headlineContent = { Text(title, style = MaterialTheme.typography.titleSmall) },
            supportingContent = {
                Text(
                    summary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            },
            leadingContent = {
                Box(
                    Modifier
                        .size(40.dp)
                        .clip(badgeShape)
                        .background(accent.copy(alpha = 0.12f)),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(icon, null, tint = accent, modifier = Modifier.size(20.dp))
                }
            },
            trailingContent = {
                Icon(
                    Icons.AutoMirrored.Outlined.KeyboardArrowRight,
                    null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.7f),
                )
            },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            modifier = Modifier
                .fillMaxWidth()
                .clickable(onClick = onClick),
        )
    }
}

@Composable
private fun Item(
    icon: ImageVector,
    title: String,
    value: String = "",
    enabled: Boolean = true,
    warn: Boolean = false,
    onClick: (() -> Unit)? = null,
) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = if (value.isNotEmpty()) {
            { Text(value, color = if (warn) Brand.warn else Color.Unspecified, maxLines = 3) }
        } else {
            null
        },
        leadingContent = { Icon(icon, null) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .fillMaxWidth()
            .then(if (onClick != null && enabled) Modifier.clickable(onClick = onClick) else Modifier)
            .padding(horizontal = 4.dp),
    )
}

@Composable
private fun Toggle(icon: ImageVector, title: String, desc: String, value: Boolean, onChange: (Boolean) -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(desc) },
        leadingContent = { Icon(icon, null) },
        trailingContent = { YunshuSwitch(checked = value, onCheckedChange = onChange) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onChange(!value) }
            .padding(horizontal = 4.dp),
    )
}

@Composable
private fun CheckRow(icon: ImageVector, title: String, desc: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(desc) },
        leadingContent = { Icon(icon, null) },
        trailingContent = { Checkbox(checked = checked, onCheckedChange = onChange) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onChange(!checked) }
            .padding(horizontal = 4.dp),
    )
}

@Composable
fun themeModeName(m: ThemeMode): String = stringResource(
    when (m) {
        ThemeMode.AUTO -> R.string.theme_auto
        ThemeMode.LIGHT -> R.string.theme_light
        ThemeMode.DARK -> R.string.theme_dark
    },
)

@Composable
fun presetName(p: Preset): String = stringResource(
    when (p) {
        Preset.SAVER -> R.string.preset_saver
        Preset.BALANCED -> R.string.preset_balanced
        Preset.SMOOTH -> R.string.preset_smooth
        Preset.HD -> R.string.preset_hd
        Preset.NATIVE -> R.string.preset_native
        Preset.ULTRA -> R.string.preset_ultra
        Preset.EXTREME -> R.string.preset_extreme
    },
)

@Composable
fun presetDesc(p: Preset): String = stringResource(
    when (p) {
        Preset.SAVER -> R.string.preset_saver_desc
        Preset.BALANCED -> R.string.preset_balanced_desc
        Preset.SMOOTH -> R.string.preset_smooth_desc
        Preset.HD -> R.string.preset_hd_desc
        Preset.NATIVE -> R.string.preset_native_desc
        Preset.ULTRA -> R.string.preset_ultra_desc
        Preset.EXTREME -> R.string.preset_extreme_desc
    },
)


@Composable
fun touchModeName(m: TouchMode): String = stringResource(
    when (m) {
        TouchMode.AUTO -> R.string.mode_auto
        TouchMode.TRACKPAD -> R.string.mode_trackpad
        TouchMode.TOUCH -> R.string.mode_touch
    },
)

@Composable
fun touchModeDesc(m: TouchMode): String = stringResource(
    when (m) {
        TouchMode.AUTO -> R.string.mode_auto_desc
        TouchMode.TRACKPAD -> R.string.mode_trackpad_desc
        TouchMode.TOUCH -> R.string.mode_touch_desc
    },
)

@Composable
fun wheelModeName(m: WheelMode): String = stringResource(
    when (m) {
        WheelMode.ADAPTIVE -> R.string.wheel_mode_adaptive
        WheelMode.LINEAR -> R.string.wheel_mode_linear
    },
)

@Composable
fun wheelModeDesc(m: WheelMode): String = stringResource(
    when (m) {
        WheelMode.ADAPTIVE -> R.string.wheel_mode_adaptive_desc
        WheelMode.LINEAR -> R.string.wheel_mode_linear_desc
    },
)

/** 百分比设置（[min]..[max]，按 [step] 取整）：拖动滑块，保存时才写进设置 */
@Composable
private fun PercentSliderDialog(
    title: String,
    initial: Int,
    min: Int,
    max: Int,
    step: Int,
    onDismiss: () -> Unit,
    onSave: (Int) -> Unit,
) {
    var value by remember(initial, min, max) { mutableIntStateOf(initial.coerceIn(min, max)) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            Column {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                    Text(stringResource(R.string.percent, min), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Text(stringResource(R.string.percent, value), style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.primary)
                    Text(stringResource(R.string.percent, max), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                Spacer(Modifier.height(4.dp))
                Slider(
                    value = value.toFloat(),
                    onValueChange = { value = snapPercent(it, min, max, step) },
                    valueRange = min.toFloat()..max.toFloat(),
                )
            }
        },
        confirmButton = { TextButton(onClick = { onSave(value) }) { Text(stringResource(R.string.save)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}
