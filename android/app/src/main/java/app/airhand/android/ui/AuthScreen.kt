package app.airhand.android.ui

import android.graphics.BitmapFactory
import android.os.Build
import android.os.SystemClock
import android.util.Base64
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.ArrowForward
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Pin
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.airhand.android.AirhandApp
import app.airhand.android.R
import app.airhand.android.core.QrCode
import app.airhand.android.data.AccountManager
import app.airhand.android.ui.theme.Brand
import app.airhand.android.ui.theme.resolveDarkTheme
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.roundToInt

private enum class AndroidAuthTab { QR, SMS, PASSWORD, RESET }

/**
 * Android 受邀用户登录门禁界面：
 * 支持另一台已登录设备扫码登录、手机号验证码登录/注册（可同步设密码）、密码登录与短信重置密码；未登录前不展示相机扫码按钮。
 */
@Composable
fun AuthScreen(
    onAuthenticated: () -> Unit,
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val accountState by app.account.state.collectAsState()
    val settings by app.settings.flow.collectAsState()
    val isDark = resolveDarkTheme(settings.themeMode)
    val goodColor = Brand.goodText(isDark)
    val isTv = remember { AirhandApp.isTv(ctx) }

    var tab by remember { mutableStateOf(if (isTv) AndroidAuthTab.QR else AndroidAuthTab.SMS) }
    var phone by remember { mutableStateOf("") }
    var smsCode by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var confirmPassword by remember { mutableStateOf("") }
    var alsoSetPassword by remember { mutableStateOf(false) }
    var showPassword by remember { mutableStateOf(false) }
    var showConfirmPassword by remember { mutableStateOf(false) }

    // 本台 Android 展示登录二维码，供另一台已登录设备扫码授权
    var qrSession by remember { mutableStateOf<AccountManager.QrCreateResult?>(null) }
    var qrBitmap by remember { mutableStateOf<ImageBitmap?>(null) }
    var qrStatus by remember { mutableStateOf("loading") } // loading | pending | scanned | rejected | expired | error
    var qrMaskedPhone by remember { mutableStateOf<String?>(null) }
    var qrRemaining by remember { mutableIntStateOf(0) }
    var qrRefreshSeq by remember { mutableIntStateOf(0) }

    var cooldown by remember { mutableIntStateOf(0) }
    var sendingSms by remember { mutableStateOf(false) }
    var submitting by remember { mutableStateOf(false) }
    var switchingAccount by remember { mutableStateOf<String?>(null) }
    var error by remember(accountState.notice) {
        mutableStateOf(accountState.notice?.let { AccountManager.formatError(ctx, it) })
    }
    var infoMsg by remember { mutableStateOf<String?>(null) }
    var captchaPurpose by remember { mutableStateOf<String?>(null) }
    var pendingCaptchaAction by remember { mutableStateOf<((String) -> Unit)?>(null) }

    LaunchedEffect(cooldown) {
        if (cooldown > 0) {
            delay(1000L)
            cooldown -= 1
        }
    }

    LaunchedEffect(tab, qrRefreshSeq) {
        if (tab != AndroidAuthTab.QR) return@LaunchedEffect
        qrStatus = "loading"
        qrSession = null
        qrBitmap = null
        qrMaskedPhone = null
        qrRemaining = 0
        val deviceName = buildString {
            val brand = Build.MANUFACTURER?.trim().orEmpty()
            val model = Build.MODEL?.trim().orEmpty()
            if (model.isNotEmpty() && model.startsWith(brand, ignoreCase = true)) {
                append(model)
            } else {
                if (brand.isNotEmpty()) append(brand).append(' ')
                append(model.ifEmpty { "Android" })
            }
        }.trim().ifEmpty { "Android" }
        val platform = if (isTv) "android-tv" else "android"
        val res = withContext(Dispatchers.IO) { app.account.qrCreate(deviceName, platform) }
        res.onSuccess { created ->
            val bmp = withContext(Dispatchers.Default) {
                QrCode.toBitmap(created.qrPayload, pixelSize = 512)?.asImageBitmap()
            }
            if (bmp != null) {
                qrSession = created
                qrBitmap = bmp
                qrRemaining = created.expiresIn.coerceAtLeast(30)
                qrStatus = "pending"
            } else {
                qrStatus = "error"
            }
        }.onFailure { e ->
            qrStatus = "error"
            error = AccountManager.formatError(ctx, e.message)
        }
    }

    LaunchedEffect(tab, qrSession, qrStatus) {
        if (tab != AndroidAuthTab.QR) return@LaunchedEffect
        val cur = qrSession ?: return@LaunchedEffect
        if (qrStatus != "pending" && qrStatus != "scanned") return@LaunchedEffect
        while (true) {
            delay(1600L)
            val pollRes = withContext(Dispatchers.IO) { app.account.qrPoll(cur.qrId, cur.pollSecret) }
            pollRes.onSuccess { p ->
                p.expiresIn?.let { qrRemaining = it.coerceAtLeast(0) }
                when (p.status) {
                    "approved" -> {
                        app.onAccountLoggedIn()
                        onAuthenticated()
                        return@LaunchedEffect
                    }
                    "scanned" -> {
                        qrStatus = "scanned"
                        qrMaskedPhone = p.phoneMasked
                    }
                    "rejected" -> {
                        qrStatus = "rejected"
                        return@LaunchedEffect
                    }
                    "expired" -> {
                        qrStatus = "expired"
                        qrRemaining = 0
                        return@LaunchedEffect
                    }
                }
            }.onFailure { e ->
                if (e.message.orEmpty().contains("qr_expired")) {
                    qrStatus = "expired"
                    qrRemaining = 0
                    return@LaunchedEffect
                }
            }
        }
    }

    LaunchedEffect(tab, qrRemaining, qrStatus) {
        if (tab == AndroidAuthTab.QR && (qrStatus == "pending" || qrStatus == "scanned") && qrRemaining > 0) {
            delay(1000L)
            qrRemaining = (qrRemaining - 1).coerceAtLeast(0)
            if (qrRemaining == 0) qrStatus = "expired"
        }
    }

    fun switchTab(next: AndroidAuthTab) {
        tab = next
        error = null
        infoMsg = null
    }

    fun switchSavedAccount(userId: String) {
        if (switchingAccount != null) return
        switchingAccount = userId
        error = null
        scope.launch {
            val result = withContext(Dispatchers.IO) { app.account.switchSavedAccount(userId) }
            switchingAccount = null
            result.onSuccess {
                app.onAccountLoggedIn()
                onAuthenticated()
            }.onFailure { e ->
                error = AccountManager.formatError(ctx, e.message)
            }
        }
    }

    fun sendSmsCode() {
        if (sendingSms || cooldown > 0) return
        val p = phone.trim()
        if (p.isEmpty()) {
            error = ctx.getString(R.string.auth_err_invalid_phone)
            return
        }
        error = null
        infoMsg = null
        captchaPurpose = "sms"
        pendingCaptchaAction = { captchaToken ->
            sendingSms = true
            scope.launch {
                val res = withContext(Dispatchers.IO) { app.account.sendSms(p, captchaToken) }
                sendingSms = false
                res.onSuccess {
                    cooldown = 60
                    infoMsg = ctx.getString(R.string.auth_sms_sent)
                }.onFailure { e ->
                    val raw = e.message.orEmpty()
                    Regex("""AUTH:cooldown:(\d+)""").find(raw)?.groupValues?.getOrNull(1)?.toIntOrNull()?.let {
                        cooldown = it
                    }
                    error = AccountManager.formatError(ctx, raw)
                }
            }
        }
    }

    fun submit() {
        if (submitting) return
        val p = phone.trim()
        error = null
        infoMsg = null
        if (p.isEmpty()) {
            error = ctx.getString(R.string.auth_err_invalid_phone)
            return
        }
        when (tab) {
            AndroidAuthTab.QR -> return
            AndroidAuthTab.SMS -> {
                if (!smsCode.trim().matches(Regex("""^\d{4,8}$"""))) {
                    error = ctx.getString(R.string.auth_err_otp_invalid)
                    return
                }
                if (alsoSetPassword) {
                    if (!AccountManager.validatePassword(password)) {
                        error = ctx.getString(R.string.auth_err_password_rule)
                        return
                    }
                    if (password != confirmPassword) {
                        error = ctx.getString(R.string.auth_err_password_mismatch)
                        return
                    }
                }
            }
            AndroidAuthTab.PASSWORD -> {
                if (password.isEmpty()) {
                    error = ctx.getString(R.string.auth_err_invalid_credentials)
                    return
                }
            }
            AndroidAuthTab.RESET -> {
                if (!smsCode.trim().matches(Regex("""^\d{4,8}$"""))) {
                    error = ctx.getString(R.string.auth_err_otp_invalid)
                    return
                }
                if (!AccountManager.validatePassword(password)) {
                    error = ctx.getString(R.string.auth_err_password_rule)
                    return
                }
                if (password != confirmPassword) {
                    error = ctx.getString(R.string.auth_err_password_mismatch)
                    return
                }
            }
        }
        val activeTab = tab
        val codeClean = smsCode.trim()
        val pwVal = password
        val setPw = alsoSetPassword
        captchaPurpose = if (activeTab == AndroidAuthTab.RESET) "reset" else "login"
        pendingCaptchaAction = { captchaToken ->
            submitting = true
            scope.launch {
                val res = withContext(Dispatchers.IO) {
                    when (activeTab) {
                        AndroidAuthTab.SMS -> app.account.verifySms(p, codeClean, if (setPw) pwVal else null, captchaToken)
                        AndroidAuthTab.PASSWORD -> app.account.loginPassword(p, pwVal, captchaToken)
                        AndroidAuthTab.RESET -> app.account.resetPassword(p, codeClean, pwVal, captchaToken)
                        AndroidAuthTab.QR -> Result.failure(IllegalStateException("qr"))
                    }
                }
                submitting = false
                res.onSuccess {
                    app.onAccountLoggedIn()
                    onAuthenticated()
                }.onFailure { e ->
                    error = AccountManager.formatError(ctx, e.message)
                }
            }
        }
    }

    val fieldShape = RoundedCornerShape(16.dp)
    val fieldColors = OutlinedTextFieldDefaults.colors(
        focusedContainerColor = MaterialTheme.colorScheme.surfaceContainer,
        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
        disabledContainerColor = MaterialTheme.colorScheme.surfaceContainerLow.copy(alpha = 0.6f),
        focusedBorderColor = MaterialTheme.colorScheme.primary.copy(alpha = 0.55f),
        unfocusedBorderColor = Color.Transparent,
    )

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background)
            .drawBehind {
                // 顶部柔和极光氛围光晕（深/浅色双主题与任意屏幕尺寸自适应）
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(
                            Brand.c2.copy(alpha = if (isDark) 0.24f else 0.14f),
                            Brand.c1.copy(alpha = if (isDark) 0.13f else 0.07f),
                            Color.Transparent,
                        ),
                        center = Offset(size.width * 0.22f, size.height * 0.08f),
                        radius = size.minDimension * 0.85f,
                    ),
                )
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(
                            Brand.c3.copy(alpha = if (isDark) 0.15f else 0.10f),
                            Color.Transparent,
                        ),
                        center = Offset(size.width * 0.86f, size.height * 0.14f),
                        radius = size.minDimension * 0.65f,
                    ),
                )
            },
    ) {

        Box(
            modifier = Modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp, vertical = 28.dp),
            contentAlignment = Alignment.Center,
        ) {
            Column(
                modifier = Modifier
                    .widthIn(max = 420.dp)
                    .fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                // 品牌图标与主标题区
                Surface(
                    shape = RoundedCornerShape(22.dp),
                    color = if (isDark) Color(0xFF151A2B) else Color.White,
                    border = BorderStroke(
                        1.dp,
                        if (isDark) Brand.accent.copy(alpha = 0.34f) else MaterialTheme.colorScheme.outlineVariant,
                    ),
                    shadowElevation = if (isDark) 0.dp else 10.dp,
                ) {
                    Box(
                        modifier = Modifier
                            .size(72.dp)
                            .background(
                                Brush.linearGradient(
                                    listOf(
                                        Brand.c1.copy(alpha = if (isDark) 0.22f else 0.10f),
                                        Brand.c2.copy(alpha = if (isDark) 0.16f else 0.08f),
                                        Brand.c3.copy(alpha = if (isDark) 0.14f else 0.08f),
                                    ),
                                ),
                            ),
                        contentAlignment = Alignment.Center,
                    ) {
                        Logo(44.dp)
                    }
                }

                Spacer(Modifier.height(16.dp))

                Text(
                    stringResource(R.string.auth_title),
                    style = MaterialTheme.typography.headlineMedium,
                    fontWeight = FontWeight.Bold,
                    color = MaterialTheme.colorScheme.onBackground,
                )

                Spacer(Modifier.height(6.dp))

                Text(
                    stringResource(R.string.auth_subtitle),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(horizontal = 10.dp),
                )

                Spacer(Modifier.height(12.dp))

                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.primary.copy(alpha = if (isDark) 0.16f else 0.09f),
                ) {
                    Row(
                        Modifier.padding(horizontal = 12.dp, vertical = 5.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Icon(
                            Icons.Outlined.VerifiedUser,
                            null,
                            modifier = Modifier.size(14.dp),
                            tint = MaterialTheme.colorScheme.primary,
                        )
                        Text(
                            stringResource(R.string.auth_invite_only_badge),
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    }
                }

                if (accountState.savedAccounts.isNotEmpty()) {
                    Spacer(Modifier.height(16.dp))
                    Surface(
                        shape = RoundedCornerShape(24.dp),
                        color = if (isDark) MaterialTheme.colorScheme.surfaceContainer else Color.White,
                        border = BorderStroke(0.75.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)),
                        shadowElevation = if (isDark) 0.dp else 4.dp,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(
                                stringResource(R.string.auth_saved_accounts_title),
                                style = MaterialTheme.typography.labelLarge,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                fontWeight = FontWeight.SemiBold,
                            )
                            accountState.savedAccounts.forEach { saved ->
                                Surface(
                                    shape = RoundedCornerShape(16.dp),
                                    color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = if (isDark) 0.72f else 0.78f),
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(horizontal = 12.dp, vertical = 10.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                                    ) {
                                        Box(
                                            Modifier
                                                .size(34.dp)
                                                .clip(RoundedCornerShape(11.dp))
                                                .background(MaterialTheme.colorScheme.primary.copy(alpha = if (isDark) 0.2f else 0.12f)),
                                            contentAlignment = Alignment.Center,
                                        ) {
                                            Icon(
                                                Icons.Outlined.Smartphone,
                                                null,
                                                tint = MaterialTheme.colorScheme.primary,
                                                modifier = Modifier.size(18.dp),
                                            )
                                        }
                                        Text(
                                            saved.phone.takeIf { it.isNotBlank() }?.let(AccountManager::maskPhone)
                                                ?: saved.userId.take(16),
                                            modifier = Modifier.weight(1f),
                                            style = MaterialTheme.typography.bodyMedium,
                                            fontWeight = FontWeight.SemiBold,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        FilledTonalButton(
                                            enabled = switchingAccount == null && !submitting,
                                            onClick = { switchSavedAccount(saved.userId) },
                                            shape = CircleShape,
                                            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 6.dp),
                                        ) {
                                            Text(
                                                if (switchingAccount == saved.userId) {
                                                    stringResource(R.string.connecting)
                                                } else {
                                                    stringResource(R.string.auth_switch_account)
                                                },
                                                fontWeight = FontWeight.SemiBold,
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                Spacer(Modifier.height(22.dp))

                // 主登录卡片
                Surface(
                    shape = RoundedCornerShape(26.dp),
                    color = if (isDark) MaterialTheme.colorScheme.surfaceContainer else Color.White,
                    border = BorderStroke(
                        0.75.dp,
                        MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f),
                    ),
                    shadowElevation = if (isDark) 0.dp else 6.dp,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 20.dp, vertical = 22.dp),
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        if (tab == AndroidAuthTab.RESET) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                TextButton(
                                    onClick = { switchTab(AndroidAuthTab.PASSWORD) },
                                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 4.dp),
                                ) {
                                    Icon(
                                        Icons.AutoMirrored.Outlined.ArrowBack,
                                        null,
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Spacer(Modifier.width(4.dp))
                                    Text(
                                        stringResource(R.string.auth_back_password),
                                        style = MaterialTheme.typography.labelLarge,
                                    )
                                }
                                Text(
                                    stringResource(R.string.auth_tab_reset),
                                    style = MaterialTheme.typography.titleSmall,
                                    color = MaterialTheme.colorScheme.onSurface,
                                )
                            }
                        } else {
                            // 弹簧滑动悬浮胶囊切换器
                            val authTabs = listOf(
                                AndroidAuthTab.QR to YunshuSegment(stringResource(R.string.auth_tab_qr), Icons.Outlined.QrCode2),
                                AndroidAuthTab.SMS to YunshuSegment(stringResource(R.string.auth_tab_sms_short), Icons.Outlined.Pin),
                                AndroidAuthTab.PASSWORD to YunshuSegment(stringResource(R.string.auth_tab_password), Icons.Outlined.Lock),
                            )
                            val activeAuthIdx = authTabs.indexOfFirst { it.first == tab }.coerceAtLeast(0)
                            YunshuSegmentedBar(
                                items = authTabs.map { it.second },
                                selectedIndex = activeAuthIdx,
                                onSelect = { idx -> switchTab(authTabs[idx].first) },
                                showIcons = !compactPhoneLayout(),
                                height = 44.dp,
                            )
                        }

                        AnimatedVisibility(
                            visible = !error.isNullOrBlank(),
                            enter = fadeIn() + expandVertically(),
                            exit = fadeOut() + shrinkVertically(),
                        ) {
                            Surface(
                                shape = RoundedCornerShape(16.dp),
                                color = MaterialTheme.colorScheme.errorContainer,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Icon(
                                        Icons.Outlined.ErrorOutline,
                                        null,
                                        modifier = Modifier.size(18.dp),
                                        tint = MaterialTheme.colorScheme.error,
                                    )
                                    Text(
                                        error.orEmpty(),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onErrorContainer,
                                    )
                                }
                            }
                        }

                        AnimatedVisibility(
                            visible = !infoMsg.isNullOrBlank(),
                            enter = fadeIn() + expandVertically(),
                            exit = fadeOut() + shrinkVertically(),
                        ) {
                            Surface(
                                shape = RoundedCornerShape(16.dp),
                                color = goodColor.copy(alpha = if (isDark) 0.16f else 0.10f),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Icon(
                                        Icons.Outlined.CheckCircle,
                                        null,
                                        modifier = Modifier.size(18.dp),
                                        tint = goodColor,
                                    )
                                    Text(
                                        infoMsg.orEmpty(),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = goodColor,
                                    )
                                }
                            }
                        }

                        if (tab == AndroidAuthTab.QR) {
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 4.dp),
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                val stale = qrStatus == "expired" || qrStatus == "rejected" || qrStatus == "error"
                                Surface(
                                    shape = RoundedCornerShape(18.dp),
                                    color = Color.White,
                                    border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                                    shadowElevation = if (isDark) 0.dp else 4.dp,
                                ) {
                                    Box(
                                        modifier = Modifier.size(216.dp),
                                        contentAlignment = Alignment.Center,
                                    ) {
                                        val bmp = qrBitmap
                                        if (bmp != null) {
                                            Image(
                                                bitmap = bmp,
                                                contentDescription = stringResource(R.string.auth_tab_qr),
                                                contentScale = ContentScale.Fit,
                                                modifier = Modifier
                                                    .fillMaxSize()
                                                    .padding(10.dp),
                                            )
                                        } else if (qrStatus == "loading") {
                                            CircularProgressIndicator(Modifier.size(28.dp), strokeWidth = 2.5.dp)
                                        }
                                        if (stale) {
                                            Box(
                                                modifier = Modifier
                                                    .fillMaxSize()
                                                    .background(Color(0xD60F172A)),
                                                contentAlignment = Alignment.Center,
                                            ) {
                                                Column(
                                                    horizontalAlignment = Alignment.CenterHorizontally,
                                                    verticalArrangement = Arrangement.spacedBy(10.dp),
                                                    modifier = Modifier.padding(16.dp),
                                                ) {
                                                    Text(
                                                        stringResource(
                                                            when (qrStatus) {
                                                                "rejected" -> R.string.auth_qr_rejected
                                                                else -> R.string.auth_qr_expired
                                                            },
                                                        ),
                                                        color = Color.White,
                                                        style = MaterialTheme.typography.bodySmall,
                                                        textAlign = TextAlign.Center,
                                                    )
                                                    FilledTonalButton(
                                                        onClick = {
                                                            error = null
                                                            qrRefreshSeq += 1
                                                        },
                                                        shape = RoundedCornerShape(12.dp),
                                                    ) {
                                                        Icon(Icons.Outlined.Refresh, null, Modifier.size(16.dp))
                                                        Spacer(Modifier.width(6.dp))
                                                        Text(stringResource(R.string.auth_qr_refresh))
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                if (qrStatus == "scanned") {
                                    Surface(
                                        shape = CircleShape,
                                        color = goodColor.copy(alpha = if (isDark) 0.18f else 0.12f),
                                        border = BorderStroke(1.dp, goodColor.copy(alpha = 0.35f)),
                                    ) {
                                        Row(
                                            Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        ) {
                                            Icon(Icons.Outlined.CheckCircle, null, tint = goodColor, modifier = Modifier.size(16.dp))
                                            Text(
                                                stringResource(R.string.auth_qr_scanned, qrMaskedPhone ?: "AirHand"),
                                                style = MaterialTheme.typography.bodySmall,
                                                color = goodColor,
                                            )
                                        }
                                    }
                                } else {
                                    Text(
                                        stringResource(R.string.auth_qr_hint),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        textAlign = TextAlign.Center,
                                    )
                                }

                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    if (qrRemaining > 0 && (qrStatus == "pending" || qrStatus == "scanned")) {
                                        Text(
                                            stringResource(R.string.auth_qr_remaining, qrRemaining),
                                            style = MaterialTheme.typography.labelSmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                    TextButton(
                                        onClick = {
                                            error = null
                                            qrRefreshSeq += 1
                                        },
                                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                                    ) {
                                        Icon(Icons.Outlined.Refresh, null, Modifier.size(15.dp))
                                        Spacer(Modifier.width(4.dp))
                                        Text(stringResource(R.string.auth_qr_refresh), style = MaterialTheme.typography.labelMedium)
                                    }
                                }
                            }
                        } else {
                        OutlinedTextField(
                            value = phone,
                            onValueChange = { phone = it; error = null },
                            label = { Text(stringResource(R.string.auth_phone)) },
                            placeholder = { Text(stringResource(R.string.auth_phone_placeholder)) },
                            leadingIcon = {
                                Icon(
                                    Icons.Outlined.Smartphone,
                                    null,
                                    modifier = Modifier.size(19.dp),
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            },
                            singleLine = true,
                            enabled = !submitting,
                            shape = fieldShape,
                            colors = fieldColors,
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Phone),
                            modifier = Modifier.fillMaxWidth(),
                        )

                        if (tab == AndroidAuthTab.SMS || tab == AndroidAuthTab.RESET) {
                            Row(
                                Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                OutlinedTextField(
                                    value = smsCode,
                                    onValueChange = { smsCode = it.filter(Char::isDigit).take(8); error = null },
                                    label = { Text(stringResource(R.string.auth_sms_code)) },
                                    leadingIcon = {
                                        Icon(
                                            Icons.Outlined.Pin,
                                            null,
                                            modifier = Modifier.size(19.dp),
                                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    },
                                    singleLine = true,
                                    enabled = !submitting,
                                    shape = fieldShape,
                                    colors = fieldColors,
                                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                                    modifier = Modifier.weight(1f),
                                )
                                FilledTonalButton(
                                    onClick = { sendSmsCode() },
                                    enabled = !sendingSms && cooldown <= 0 && phone.isNotBlank() && !submitting,
                                    shape = fieldShape,
                                    contentPadding = PaddingValues(horizontal = 14.dp),
                                    modifier = Modifier
                                        .padding(top = 6.dp)
                                        .height(54.dp),
                                ) {
                                    Text(
                                        when {
                                            cooldown > 0 -> stringResource(R.string.auth_resend_after, cooldown)
                                            sendingSms -> stringResource(R.string.auth_sending)
                                            else -> stringResource(R.string.auth_send_code)
                                        },
                                        maxLines = 1,
                                    )
                                }
                            }
                        }

                        if (tab == AndroidAuthTab.SMS) {
                            Surface(
                                shape = fieldShape,
                                color = if (alsoSetPassword) {
                                    MaterialTheme.colorScheme.primary.copy(alpha = if (isDark) 0.14f else 0.08f)
                                } else {
                                    MaterialTheme.colorScheme.surfaceContainerHigh
                                },
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(fieldShape)
                                    .clickable(enabled = !submitting) { alsoSetPassword = !alsoSetPassword },
                            ) {
                                Row(
                                    Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Checkbox(
                                        checked = alsoSetPassword,
                                        onCheckedChange = { alsoSetPassword = it },
                                        enabled = !submitting,
                                    )
                                    Text(
                                        stringResource(R.string.auth_also_set_password),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurface,
                                    )
                                }
                            }
                        }

                        if (tab == AndroidAuthTab.PASSWORD || tab == AndroidAuthTab.RESET || (tab == AndroidAuthTab.SMS && alsoSetPassword)) {
                            OutlinedTextField(
                                value = password,
                                onValueChange = { password = it; error = null },
                                label = {
                                    Text(
                                        stringResource(
                                            if (tab == AndroidAuthTab.PASSWORD) R.string.auth_password else R.string.auth_new_password,
                                        ),
                                    )
                                },
                                leadingIcon = {
                                    Icon(
                                        Icons.Outlined.Lock,
                                        null,
                                        modifier = Modifier.size(19.dp),
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                },
                                trailingIcon = {
                                    IconButton(onClick = { showPassword = !showPassword }) {
                                        Icon(
                                            if (showPassword) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                                            null,
                                            modifier = Modifier.size(19.dp),
                                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                },
                                supportingText = if (tab != AndroidAuthTab.PASSWORD) {
                                    { Text(stringResource(R.string.auth_password_rule_hint)) }
                                } else null,
                                singleLine = true,
                                enabled = !submitting,
                                shape = fieldShape,
                                colors = fieldColors,
                                visualTransformation = if (showPassword) VisualTransformation.None else PasswordVisualTransformation(),
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }

                        if (tab == AndroidAuthTab.RESET || (tab == AndroidAuthTab.SMS && alsoSetPassword)) {
                            OutlinedTextField(
                                value = confirmPassword,
                                onValueChange = { confirmPassword = it; error = null },
                                label = { Text(stringResource(R.string.auth_confirm_password)) },
                                leadingIcon = {
                                    Icon(
                                        Icons.Outlined.Lock,
                                        null,
                                        modifier = Modifier.size(19.dp),
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                },
                                trailingIcon = {
                                    IconButton(onClick = { showConfirmPassword = !showConfirmPassword }) {
                                        Icon(
                                            if (showConfirmPassword) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                                            null,
                                            modifier = Modifier.size(19.dp),
                                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                },
                                singleLine = true,
                                enabled = !submitting,
                                shape = fieldShape,
                                colors = fieldColors,
                                visualTransformation = if (showConfirmPassword) VisualTransformation.None else PasswordVisualTransformation(),
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }

                        if (tab == AndroidAuthTab.PASSWORD) {
                            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) {
                                TextButton(
                                    onClick = { switchTab(AndroidAuthTab.RESET) },
                                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp),
                                ) {
                                    Text(
                                        stringResource(R.string.auth_forgot_password),
                                        style = MaterialTheme.typography.labelMedium,
                                    )
                                }
                            }
                        }

                        Spacer(Modifier.height(2.dp))

                        // 柔和渐变主操作按钮
                        val ctaShape = RoundedCornerShape(16.dp)
                        Button(
                            onClick = { submit() },
                            enabled = !submitting,
                            shape = ctaShape,
                            colors = ButtonDefaults.buttonColors(
                                containerColor = Color.Transparent,
                                disabledContainerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                                contentColor = Color.White,
                            ),
                            contentPadding = PaddingValues(0.dp),
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(52.dp),
                        ) {
                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .background(
                                        if (!submitting) Brand.gradient
                                        else SolidColor(MaterialTheme.colorScheme.surfaceContainerHighest),
                                    ),
                                contentAlignment = Alignment.Center,
                            ) {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.Center,
                                ) {
                                    if (submitting) {
                                        CircularProgressIndicator(
                                            Modifier.size(18.dp),
                                            strokeWidth = 2.dp,
                                            color = MaterialTheme.colorScheme.primary,
                                        )
                                        Spacer(Modifier.width(10.dp))
                                    }
                                    Text(
                                        stringResource(
                                            when (tab) {
                                                AndroidAuthTab.SMS -> R.string.auth_sms_submit
                                                AndroidAuthTab.PASSWORD -> R.string.auth_login_btn
                                                AndroidAuthTab.RESET -> R.string.auth_reset_submit
                                                AndroidAuthTab.QR -> R.string.auth_login_btn
                                            },
                                        ),
                                        fontSize = 15.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        color = if (!submitting) Color.White else MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }
                        }
                    }
                }

                if (tab == AndroidAuthTab.SMS) {
                    Spacer(Modifier.height(14.dp))
                    Text(
                        stringResource(R.string.auth_auto_register_hint),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.padding(horizontal = 12.dp),
                    )
                }
            }
        }
    }

    val activeCaptchaPurpose = captchaPurpose
    val activeCaptchaAction = pendingCaptchaAction
    if (activeCaptchaPurpose != null && activeCaptchaAction != null) {
        SliderCaptchaDialog(
            purpose = activeCaptchaPurpose,
            onDismiss = {
                captchaPurpose = null
                pendingCaptchaAction = null
            },
            onVerified = { token ->
                captchaPurpose = null
                pendingCaptchaAction = null
                activeCaptchaAction(token)
            },
        )
    }
}

/**
 * Android 扫描 Windows 登录二维码后的授权确认弹窗：
 * 先调用 `/v1/auth/qr/scan` 通知电脑端「已扫码」，用户确认后调用 `/v1/auth/qr/confirm`。
 */
@Composable
fun AuthQrConfirmDialog(
    qrId: String,
    onResult: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    var info by remember(qrId) { mutableStateOf<AccountManager.QrScanInfo?>(null) }
    var loading by remember(qrId) { mutableStateOf(true) }
    var busy by remember(qrId) { mutableStateOf(false) }
    var error by remember(qrId) { mutableStateOf<String?>(null) }

    LaunchedEffect(qrId) {
        loading = true
        error = null
        val res = withContext(Dispatchers.IO) { app.account.qrScan(qrId) }
        loading = false
        res.onSuccess { info = it }
            .onFailure { error = AccountManager.formatError(ctx, it.message) }
    }

    fun confirm(approve: Boolean) {
        if (busy) return
        busy = true
        scope.launch {
            val res = withContext(Dispatchers.IO) { app.account.qrConfirm(qrId, approve) }
            busy = false
            res.onSuccess {
                onResult(
                    ctx.getString(
                        if (approve) R.string.auth_qr_approved_toast else R.string.auth_qr_rejected_toast,
                    ),
                )
                onDismiss()
            }.onFailure { e ->
                error = AccountManager.formatError(ctx, e.message)
            }
        }
    }

    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        icon = { Icon(Icons.Outlined.Computer, null) },
        title = { Text(stringResource(R.string.auth_qr_confirm_title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                when {
                    loading -> Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                        Text(stringResource(R.string.auth_qr_loading_info))
                    }
                    error != null -> Text(error!!, color = MaterialTheme.colorScheme.error)
                    info != null -> {
                        Text(
                            stringResource(
                                R.string.auth_qr_confirm_body,
                                info!!.deviceName,
                                info!!.platform.uppercase(),
                                AccountManager.maskPhone(info!!.phone),
                            ),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }
        },
        dismissButton = {
            TextButton(
                enabled = !busy,
                onClick = {
                    if (info != null) confirm(false) else onDismiss()
                },
            ) {
                Text(stringResource(R.string.cancel))
            }
        },
        confirmButton = {
            Button(
                enabled = !loading && !busy && info != null,
                onClick = { confirm(true) },
            ) {
                Text(stringResource(R.string.auth_qr_confirm_approve))
            }
        },
    )
}

/** 已登录状态下在 Android 设置里设置 / 修改 / 短信重置密码弹窗 */
@Composable
fun ChangePasswordDialog(
    phone: String,
    passwordSet: Boolean,
    onDone: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    var useSms by remember { mutableStateOf(false) }
    var curPw by remember { mutableStateOf("") }
    var showCurPw by remember { mutableStateOf(false) }
    var smsCode by remember { mutableStateOf("") }
    var newPw by remember { mutableStateOf("") }
    var showNewPw by remember { mutableStateOf(false) }
    var confirmPw by remember { mutableStateOf("") }
    var showConfirmPw by remember { mutableStateOf(false) }
    var cooldown by remember { mutableIntStateOf(0) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var captchaPurpose by remember { mutableStateOf<String?>(null) }
    var pendingCaptchaAction by remember { mutableStateOf<((String) -> Unit)?>(null) }

    LaunchedEffect(cooldown) {
        if (cooldown > 0) {
            delay(1000L)
            cooldown -= 1
        }
    }

    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(stringResource(if (passwordSet) R.string.account_change_password else R.string.account_set_password)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                if (passwordSet) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        TextButton(onClick = { useSms = false; error = null }) {
                            Text(
                                stringResource(R.string.account_by_current_password),
                                color = if (!useSms) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        TextButton(onClick = { useSms = true; error = null }) {
                            Text(
                                stringResource(R.string.account_by_sms_verify),
                                color = if (useSms) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
                if (passwordSet && !useSms) {
                    OutlinedTextField(
                        value = curPw,
                        onValueChange = { curPw = it; error = null },
                        label = { Text(stringResource(R.string.account_current_password)) },
                        singleLine = true,
                        visualTransformation = if (showCurPw) VisualTransformation.None else PasswordVisualTransformation(),
                        trailingIcon = {
                            IconButton(onClick = { showCurPw = !showCurPw }) {
                                Icon(
                                    if (showCurPw) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                                    contentDescription = null,
                                )
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                if (useSms) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        OutlinedTextField(
                            value = smsCode,
                            onValueChange = { smsCode = it.filter(Char::isDigit).take(8); error = null },
                            label = { Text(stringResource(R.string.auth_sms_code)) },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                            modifier = Modifier.weight(1f),
                        )
                        FilledTonalButton(
                            enabled = cooldown <= 0 && !busy,
                            onClick = {
                                error = null
                                captchaPurpose = "sms"
                                pendingCaptchaAction = { token ->
                                    scope.launch {
                                        val r = withContext(Dispatchers.IO) { app.account.sendSms(phone, token) }
                                        r.onSuccess { cooldown = 60 }
                                            .onFailure { error = AccountManager.formatError(ctx, it.message) }
                                    }
                                }
                            },
                        ) {
                            Text(if (cooldown > 0) stringResource(R.string.auth_resend_after, cooldown) else stringResource(R.string.auth_send_code))
                        }
                    }
                }
                OutlinedTextField(
                    value = newPw,
                    onValueChange = { newPw = it; error = null },
                    label = { Text(stringResource(R.string.auth_new_password)) },
                    supportingText = { Text(stringResource(R.string.auth_password_rule_hint)) },
                    singleLine = true,
                    visualTransformation = if (showNewPw) VisualTransformation.None else PasswordVisualTransformation(),
                    trailingIcon = {
                        IconButton(onClick = { showNewPw = !showNewPw }) {
                            Icon(
                                if (showNewPw) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                                contentDescription = null,
                            )
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = confirmPw,
                    onValueChange = { confirmPw = it; error = null },
                    label = { Text(stringResource(R.string.auth_confirm_password)) },
                    singleLine = true,
                    visualTransformation = if (showConfirmPw) VisualTransformation.None else PasswordVisualTransformation(),
                    trailingIcon = {
                        IconButton(onClick = { showConfirmPw = !showConfirmPw }) {
                            Icon(
                                if (showConfirmPw) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                                contentDescription = null,
                            )
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                )
                if (!error.isNullOrBlank()) {
                    Text(error!!, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
                }
            }
        },
        dismissButton = {
            TextButton(enabled = !busy, onClick = onDismiss) { Text(stringResource(R.string.cancel)) }
        },
        confirmButton = {
            Button(
                enabled = !busy,
                onClick = {
                    if (!AccountManager.validatePassword(newPw)) {
                        error = ctx.getString(R.string.auth_err_password_rule)
                        return@Button
                    }
                    if (newPw != confirmPw) {
                        error = ctx.getString(R.string.auth_err_password_mismatch)
                        return@Button
                    }
                    if (useSms) {
                        if (!smsCode.trim().matches(Regex("""^\d{4,8}$"""))) {
                            error = ctx.getString(R.string.auth_err_otp_invalid)
                            return@Button
                        }
                        val codeVal = smsCode.trim()
                        val pwVal = newPw
                        captchaPurpose = "reset"
                        pendingCaptchaAction = { token ->
                            busy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    app.account.resetPassword(phone, codeVal, pwVal, token)
                                }
                                busy = false
                                res.onSuccess {
                                    onDone(ctx.getString(R.string.account_password_updated))
                                    onDismiss()
                                }.onFailure { e ->
                                    error = AccountManager.formatError(ctx, e.message)
                                }
                            }
                        }
                        return@Button
                    }
                    busy = true
                    scope.launch {
                        val res = withContext(Dispatchers.IO) {
                            app.account.setPassword(newPw, if (passwordSet && curPw.isNotEmpty()) curPw else null)
                        }
                        busy = false
                        res.onSuccess {
                            onDone(ctx.getString(R.string.account_password_updated))
                            onDismiss()
                        }.onFailure { e ->
                            error = AccountManager.formatError(ctx, e.message)
                        }
                    }
                },
            ) {
                Text(stringResource(R.string.account_save_password))
            }
        },
    )

    val activePurpose = captchaPurpose
    val activeAction = pendingCaptchaAction
    if (activePurpose != null && activeAction != null) {
        SliderCaptchaDialog(
            purpose = activePurpose,
            onDismiss = {
                captchaPurpose = null
                pendingCaptchaAction = null
            },
            onVerified = { token ->
                captchaPurpose = null
                pendingCaptchaAction = null
                activeAction(token)
            },
        )
    }
}

private fun decodeDataUrlBitmap(dataUrl: String): ImageBitmap? = runCatching {
    val clean = dataUrl.substringAfter("base64,", dataUrl).trim()
    if (clean.isEmpty()) return null
    val bytes = Base64.decode(clean, Base64.DEFAULT)
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
}.getOrNull()

/**
 * 服务端校验的滑块拼图人机验证弹窗（用于发送验证码、短信/密码登录与重置密码）。
 */
@Composable
fun SliderCaptchaDialog(
    purpose: String,
    onVerified: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val app = AirhandApp.instance
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val settings by app.settings.flow.collectAsState()
    val isDark = resolveDarkTheme(settings.themeMode)
    val goodColor = Brand.goodText(isDark)

    var challenge by remember { mutableStateOf<AccountManager.CaptchaChallenge?>(null) }
    var bgBmp by remember { mutableStateOf<ImageBitmap?>(null) }
    var pieceBmp by remember { mutableStateOf<ImageBitmap?>(null) }
    var status by remember { mutableStateOf("loading") } // loading | ready | verifying | passed | failed | error
    var offsetX by remember { mutableFloatStateOf(0f) }
    var reloadSeq by remember { mutableIntStateOf(0) }

    LaunchedEffect(purpose, reloadSeq) {
        status = "loading"
        offsetX = 0f
        bgBmp = null
        pieceBmp = null
        val res = withContext(Dispatchers.IO) { app.account.captchaChallenge(purpose) }
        res.onSuccess { ch ->
            val bg = withContext(Dispatchers.Default) { decodeDataUrlBitmap(ch.bgPng) }
            val pc = withContext(Dispatchers.Default) { decodeDataUrlBitmap(ch.piecePng) }
            if (bg != null && pc != null) {
                challenge = ch
                bgBmp = bg
                pieceBmp = pc
                status = "ready"
            } else {
                status = "error"
            }
        }.onFailure {
            status = "error"
        }
    }

    fun verifyResult(finalLogicalX: Int, durationMs: Long, trail: List<IntArray>) {
        val ch = challenge ?: return
        if (status != "ready") return
        status = "verifying"
        scope.launch {
            val res = withContext(Dispatchers.IO) {
                app.account.captchaVerify(ch.challengeId, finalLogicalX, durationMs, trail)
            }
            res.onSuccess { tok ->
                status = "passed"
                delay(280L)
                onVerified(tok)
            }.onFailure {
                status = "failed"
                delay(650L)
                reloadSeq += 1
            }
        }
    }

    val isTv = remember { AirhandApp.isTv(ctx) }

    AlertDialog(
        onDismissRequest = { if (status != "verifying" && status != "passed") onDismiss() },
        shape = RoundedCornerShape(22.dp),
        title = {
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Icon(
                        Icons.Outlined.VerifiedUser,
                        null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.size(20.dp),
                    )
                    Text(stringResource(R.string.auth_captcha_title), style = MaterialTheme.typography.titleMedium)
                }
                IconButton(
                    enabled = status == "ready" || status == "error" || status == "failed",
                    onClick = { reloadSeq += 1 },
                    modifier = Modifier.size(32.dp),
                ) {
                    Icon(Icons.Outlined.Refresh, stringResource(R.string.auth_captcha_refresh), Modifier.size(18.dp))
                }
            }
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                val ch = challenge
                val bg = bgBmp
                val pc = pieceBmp
                if (ch != null && bg != null && pc != null) {
                    val maxLogical = (ch.width - ch.pieceSize).coerceAtLeast(1).toFloat()
                    BoxWithConstraints(
                        modifier = Modifier
                            .fillMaxWidth()
                            .aspectRatio(ch.width.toFloat() / ch.height.toFloat())
                            .clip(RoundedCornerShape(10.dp))
                            .border(1.dp, MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(10.dp)),
                    ) {
                        val boxW = maxWidth
                        val boxH = maxHeight
                        val pieceW = boxW * (ch.pieceSize.toFloat() / ch.width.toFloat())
                        val pieceH = boxH * (ch.pieceSize.toFloat() / ch.height.toFloat())
                        val topDp = boxH * (ch.y.toFloat() / ch.height.toFloat())
                        val leftDp = boxW * (offsetX / ch.width.toFloat())
                        Image(
                            bitmap = bg,
                            contentDescription = null,
                            contentScale = ContentScale.FillBounds,
                            modifier = Modifier.fillMaxSize(),
                        )
                        Image(
                            bitmap = pc,
                            contentDescription = null,
                            contentScale = ContentScale.FillBounds,
                            modifier = Modifier
                                .offset(x = leftDp, y = topDp)
                                .size(width = pieceW, height = pieceH),
                        )
                        if (status == "verifying" || status == "passed") {
                            Box(
                                Modifier
                                    .fillMaxSize()
                                    .background(
                                        if (status == "passed") Color(0xB8057A55) else Color(0x880F172A),
                                    ),
                                contentAlignment = Alignment.Center,
                            ) {
                                if (status == "passed") {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        Icon(Icons.Outlined.Check, null, tint = Color.White)
                                        Text(stringResource(R.string.auth_captcha_passed), color = Color.White)
                                    }
                                } else {
                                    CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.5.dp, color = Color.White)
                                }
                            }
                        }
                    }

                    // 滑块轨道：手势监听挂在静止轨道容器上，彻底规避滑块自身 offset 移动导致的局部坐标系抵消问题
                    val density = LocalDensity.current
                    val thumbDp = 46.dp
                    val thumbPx = with(density) { thumbDp.toPx() }
                    BoxWithConstraints(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(46.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .background(MaterialTheme.colorScheme.surfaceContainerHighest)
                            .border(
                                1.dp,
                                when (status) {
                                    "passed" -> goodColor
                                    "failed" -> MaterialTheme.colorScheme.error
                                    else -> MaterialTheme.colorScheme.outlineVariant
                                },
                                RoundedCornerShape(12.dp),
                            ),
                    ) {
                        val trackWidthPx = with(density) { maxWidth.toPx() }
                        val maxTravelPx = (trackWidthPx - thumbPx).coerceAtLeast(1f)
                        val latestStatus by rememberUpdatedState(status)
                        val latestMaxTravelPx by rememberUpdatedState(maxTravelPx)
                        val latestMaxLogical by rememberUpdatedState(maxLogical)
                        val frac = (offsetX / maxLogical).coerceIn(0f, 1f)
                        val fillWidth = maxWidth * frac + (thumbDp / 2) * (1f - frac)
                        val thumbOffsetPx = (frac * maxTravelPx).roundToInt()

                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .pointerInput(ch.challengeId) {
                                    awaitEachGesture {
                                        val down = awaitFirstDown(requireUnconsumed = false)
                                        if (latestStatus != "ready") return@awaitEachGesture
                                        down.consume()
                                        val travel = latestMaxTravelPx.coerceAtLeast(1f)
                                        val logicalMax = latestMaxLogical.coerceAtLeast(1f)
                                        val startPointerX = down.position.x
                                        val startPointerY = down.position.y
                                        val startDxPx = if (startPointerX > thumbPx + 12f) {
                                            (startPointerX - thumbPx * 0.5f).coerceIn(0f, travel)
                                        } else {
                                            0f
                                        }
                                        val t0 = SystemClock.elapsedRealtime()
                                        val trail = ArrayList<IntArray>()
                                        val initLx = (startDxPx / travel) * logicalMax
                                        offsetX = initLx
                                        trail.add(intArrayOf(0, 0, 0))
                                        if (initLx > 0.5f) {
                                            trail.add(intArrayOf(initLx.roundToInt(), 0, 16))
                                        }

                                        var finishedNormally = false
                                        while (true) {
                                            val event = awaitPointerEvent()
                                            val change = event.changes.firstOrNull { it.id == down.id }
                                                ?: event.changes.firstOrNull()
                                                ?: break
                                            if (!change.pressed) {
                                                change.consume()
                                                finishedNormally = true
                                                break
                                            }
                                            change.consume()
                                            val curTravel = latestMaxTravelPx.coerceAtLeast(1f)
                                            val curLogicalMax = latestMaxLogical.coerceAtLeast(1f)
                                            val dxPx = (startDxPx + (change.position.x - startPointerX)).coerceIn(0f, curTravel)
                                            val dyPx = (change.position.y - startPointerY).roundToInt()
                                            val lx = (dxPx / curTravel) * curLogicalMax
                                            offsetX = lx
                                            val dt = (SystemClock.elapsedRealtime() - t0).coerceAtLeast(0L).toInt()
                                            if (trail.size < 400) {
                                                val prev = trail.lastOrNull()
                                                val lxInt = lx.roundToInt()
                                                if (prev == null || prev[0] != lxInt || dt - prev[2] >= 12) {
                                                    trail.add(intArrayOf(lxInt, dyPx, dt))
                                                }
                                            }
                                        }

                                        if (!finishedNormally || latestStatus != "ready") {
                                            offsetX = 0f
                                            return@awaitEachGesture
                                        }
                                        val finalX = offsetX.roundToInt()
                                        val dur = (SystemClock.elapsedRealtime() - t0).coerceAtLeast(1L)
                                        if (finalX < 25) {
                                            offsetX = 0f
                                        } else {
                                            if (trail.size < 4) {
                                                trail.add(intArrayOf((finalX * 0.35f).roundToInt(), 0, (dur * 0.35).toInt()))
                                                trail.add(intArrayOf((finalX * 0.7f).roundToInt(), 1, (dur * 0.7).toInt()))
                                            }
                                            trail.add(intArrayOf(finalX, 0, dur.toInt()))
                                            verifyResult(finalX, dur, trail.toList())
                                        }
                                    }
                                },
                        ) {
                            Box(
                                Modifier
                                    .fillMaxHeight()
                                    .width(fillWidth)
                                    .background(
                                        when (status) {
                                            "passed" -> goodColor.copy(alpha = 0.25f)
                                            "failed" -> MaterialTheme.colorScheme.error.copy(alpha = 0.22f)
                                            else -> MaterialTheme.colorScheme.primary.copy(alpha = 0.20f)
                                        },
                                    ),
                            )

                            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                Text(
                                    text = when (status) {
                                        "passed" -> stringResource(R.string.auth_captcha_passed)
                                        "failed" -> stringResource(R.string.auth_captcha_mismatch)
                                        "verifying" -> stringResource(R.string.auth_captcha_verifying)
                                        else -> stringResource(R.string.auth_captcha_hint)
                                    },
                                    style = MaterialTheme.typography.bodySmall,
                                    color = when (status) {
                                        "passed" -> goodColor
                                        "failed" -> MaterialTheme.colorScheme.error
                                        else -> MaterialTheme.colorScheme.onSurfaceVariant
                                    },
                                )
                            }

                            Box(
                                modifier = Modifier
                                    .offset { IntOffset(thumbOffsetPx, 0) }
                                    .padding(3.dp)
                                    .size(width = 40.dp, height = 40.dp)
                                    .clip(RoundedCornerShape(9.dp))
                                    .background(
                                        when (status) {
                                            "passed" -> goodColor
                                            "failed" -> MaterialTheme.colorScheme.error
                                            else -> MaterialTheme.colorScheme.primary
                                        },
                                    ),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(
                                    if (status == "passed") Icons.Outlined.Check else Icons.AutoMirrored.Outlined.ArrowForward,
                                    null,
                                    tint = Color.White,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    }

                    // TV 遥控器回退微调控制
                    if (isTv && status == "ready") {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedButton(
                                onClick = { offsetX = (offsetX - 8f).coerceAtLeast(0f) },
                                modifier = Modifier.weight(1f),
                            ) { Text("←") }
                            OutlinedButton(
                                onClick = { offsetX = (offsetX + 8f).coerceAtMost(maxLogical) },
                                modifier = Modifier.weight(1f),
                            ) { Text("→") }
                            Button(
                                enabled = offsetX >= 25f,
                                onClick = {
                                    val fx = offsetX.roundToInt()
                                    val trail = listOf(
                                        intArrayOf(0, 0, 0),
                                        intArrayOf((fx * 0.33f).roundToInt(), 0, 120),
                                        intArrayOf((fx * 0.66f).roundToInt(), 1, 240),
                                        intArrayOf(fx, 0, 380),
                                    )
                                    verifyResult(fx, 380L, trail)
                                },
                                modifier = Modifier.weight(1.4f),
                            ) { Text(stringResource(R.string.auth_captcha_confirm)) }
                        }
                    }
                } else {
                    Box(
                        Modifier
                            .fillMaxWidth()
                            .height(130.dp)
                            .clip(RoundedCornerShape(10.dp))
                            .background(MaterialTheme.colorScheme.surfaceContainerHighest),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (status == "error") {
                            Column(
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Text(
                                    stringResource(R.string.auth_captcha_load_fail),
                                    color = MaterialTheme.colorScheme.error,
                                    style = MaterialTheme.typography.bodySmall,
                                )
                                FilledTonalButton(onClick = { reloadSeq += 1 }) {
                                    Text(stringResource(R.string.auth_captcha_refresh))
                                }
                            }
                        } else {
                            Column(
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp)
                                Text(
                                    stringResource(R.string.auth_captcha_loading),
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {},
        dismissButton = {
            TextButton(
                enabled = status != "verifying" && status != "passed",
                onClick = onDismiss,
            ) { Text(stringResource(R.string.cancel)) }
        },
    )
}
