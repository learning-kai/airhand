package app.airhand.android.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.DesktopWindows
import androidx.compose.material.icons.outlined.LaptopMac
import androidx.compose.material.icons.outlined.PhoneAndroid
import androidx.compose.material.icons.outlined.PhoneIphone
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.airhand.android.R
import app.airhand.android.core.OsKind
import app.airhand.android.core.ServerState
import app.airhand.android.ui.theme.Brand
import app.airhand.android.ui.theme.LocalAirhandDark
import app.airhand.android.ui.theme.Mono
import kotlin.math.roundToInt

/** 应用图标 */
@Composable
fun Logo(size: Dp = 36.dp) {
    Image(painterResource(R.drawable.ic_yunshu_brand), null, Modifier.size(size))
}

fun osIcon(os: String?): ImageVector = when (OsKind.of(os)) {
    OsKind.WINDOWS -> Icons.Outlined.DesktopWindows
    OsKind.MAC -> Icons.Outlined.LaptopMac
    OsKind.LINUX -> Icons.Outlined.Terminal
    OsKind.ANDROID -> Icons.Outlined.PhoneAndroid
    OsKind.IOS -> Icons.Outlined.PhoneIphone
    OsKind.UNKNOWN -> Icons.Outlined.Computer
}

/** 平板/横屏内容区最大宽度，避免卡片在大屏上被拉成一整条 */
val ContentMaxWidth: Dp = 680.dp

/** 轻柔极细描边：仅作微弱层级提示，避免生硬线框感 */
@Composable
fun cardBorder(alpha: Float = 0.42f): BorderStroke =
    BorderStroke(0.75.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = alpha))

fun osAccent(os: String?, fallback: Color): Color = when (OsKind.of(os)) {
    OsKind.WINDOWS -> Color(0xFF4A78E8)
    OsKind.MAC -> Color(0xFF8B6CEC)
    OsKind.LINUX -> Color(0xFFD98A2B)
    OsKind.ANDROID -> Color(0xFF129B73)
    OsKind.IOS -> Color(0xFF6372F1)
    OsKind.UNKNOWN -> fallback
}

/** 设备图标（按系统），无描边柔和色调圆角徽章 */
@Composable
fun OsAvatar(os: String?, size: Dp = 44.dp, tint: Color? = null) {
    val accent = tint ?: osAccent(os, MaterialTheme.colorScheme.primary)
    val shape = RoundedCornerShape(size * 0.34f)
    Box(
        Modifier
            .size(size)
            .clip(shape)
            .background(accent.copy(alpha = 0.13f)),
        contentAlignment = Alignment.Center,
    ) {
        Icon(osIcon(os), null, tint = accent, modifier = Modifier.size(size * 0.52f))
    }
}

fun serverColor(s: ServerState): Color = when (s) {
    ServerState.Unconfigured -> Brand.accent
    ServerState.Connected -> Brand.good
    ServerState.Connecting -> Brand.warn
    is ServerState.Disconnected -> Brand.bad
}

@androidx.annotation.StringRes
fun pathLabelRes(st: app.airhand.android.core.Stats): Int = when (st.pathKind) {
    app.airhand.android.core.PathKind.LAN -> app.airhand.android.R.string.path_lan
    app.airhand.android.core.PathKind.TAILSCALE -> app.airhand.android.R.string.path_tailscale
    app.airhand.android.core.PathKind.P2P -> app.airhand.android.R.string.path_p2p
    app.airhand.android.core.PathKind.RELAY -> app.airhand.android.R.string.path_relayed
    null -> if (st.direct) app.airhand.android.R.string.path_direct else app.airhand.android.R.string.path_relayed
}

@androidx.annotation.StringRes
fun hudPathLabelRes(st: app.airhand.android.core.Stats): Int = when (st.pathKind) {
    app.airhand.android.core.PathKind.LAN -> app.airhand.android.R.string.hud_path_lan
    app.airhand.android.core.PathKind.TAILSCALE -> app.airhand.android.R.string.hud_path_tailscale
    app.airhand.android.core.PathKind.P2P -> app.airhand.android.R.string.hud_path_p2p
    app.airhand.android.core.PathKind.RELAY -> app.airhand.android.R.string.hud_path_relayed
    null -> if (st.direct) app.airhand.android.R.string.hud_path_direct else app.airhand.android.R.string.hud_path_relayed
}

@Composable
internal fun compactPhoneLayout(): Boolean {
    val config = LocalConfiguration.current
    return config.screenWidthDp < 360 || config.screenWidthDp < 360 * config.fontScale
}

/** 与服务器的连接状态：小圆点 + 语义色胶囊 */
@Composable
fun ServerPill(state: ServerState, onClick: (() -> Unit)? = null) {
    val text = when (state) {
        ServerState.Unconfigured -> stringResource(R.string.server_direct_only)
        ServerState.Connected -> stringResource(R.string.server_online)
        ServerState.Connecting -> stringResource(R.string.server_connecting)
        is ServerState.Disconnected -> stringResource(R.string.server_offline)
    }
    val dotColor by animateColorAsState(
        targetValue = serverColor(state),
        animationSpec = tween(260, easing = FastOutSlowInEasing),
        label = "serverDotColor",
    )
    Surface(
        shape = CircleShape,
        color = dotColor.copy(alpha = 0.12f),
        modifier = (if (onClick != null) Modifier.clip(CircleShape).clickable(onClick = onClick) else Modifier)
            .animateContentSize(spring(stiffness = Spring.StiffnessMediumLow)),
    ) {
        Row(Modifier.padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(7.dp).clip(CircleShape).background(dotColor))
            Spacer(Modifier.width(7.dp))
            Text(
                text,
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.Medium,
                color = MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/** 百分比滑块的值：按 [step] 取整，限制在 [min]..[max] */
fun snapPercent(raw: Float, min: Int, max: Int, step: Int): Int = ((raw / step).roundToInt() * step).coerceIn(min, max)

/** 四个主页签统一的顶部标题栏：统一高度、字号、边距与右侧快捷操作区，消除各页顶栏参差不齐 */
@Composable
fun PageHeader(
    title: String,
    modifier: Modifier = Modifier,
    leading: (@Composable () -> Unit)? = null,
    actions: @Composable RowScope.() -> Unit = {},
) {
    Row(
        modifier = modifier
            .widthIn(max = ContentMaxWidth)
            .fillMaxWidth()
            .padding(start = 20.dp, end = 12.dp, top = 18.dp, bottom = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (leading != null) {
            leading()
            Spacer(Modifier.width(10.dp))
        }
        Text(
            title,
            style = if (compactPhoneLayout()) MaterialTheme.typography.titleLarge else MaterialTheme.typography.headlineSmall,
            fontWeight = FontWeight.Bold,
            letterSpacing = (-0.4).sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        actions()
    }
}

/** 规整圆角分组容器：浅色如纸张微浮，深色低对比细腻分隔 */
@Composable
fun SettingsGroupCard(
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    val isDark = LocalAirhandDark.current
    Surface(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp),
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        shadowElevation = if (isDark) 0.dp else 1.5.dp,
        border = cardBorder(alpha = if (isDark) 0.38f else 0.28f),
    ) {
        Column(Modifier.padding(vertical = 6.dp), content = content)
    }
}

@Composable
fun SectionTitle(text: String, modifier: Modifier = Modifier, count: Int? = null) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(start = 22.dp, end = 20.dp, top = 18.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (count != null) {
            Spacer(Modifier.width(8.dp))
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
            ) {
                Text(
                    count.toString(),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                )
            }
        }
    }
}

/**
 * 云枢自定义流光弹性开关：柔和圆胶囊轨道 + 渐变激活态 + 按压横向拉伸 + 弹簧滑动纯白滑块，
 * 替代生硬的原生 Material 3 Switch，与画质液态滑条视觉统一。
 */
@Composable
fun YunshuSwitch(
    checked: Boolean,
    onCheckedChange: ((Boolean) -> Unit)?,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val isDark = LocalAirhandDark.current
    val haptic = LocalHapticFeedback.current
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val progress by animateFloatAsState(
        targetValue = if (checked) 1f else 0f,
        animationSpec = spring(dampingRatio = 0.72f, stiffness = 480f),
        label = "yunshuSwitchProgress",
    )
    val thumbStretch by animateDpAsState(
        targetValue = if (pressed && enabled) 4.dp else 0.dp,
        animationSpec = spring(dampingRatio = 0.75f, stiffness = 520f),
        label = "yunshuSwitchStretch",
    )
    val trackW = 48.dp
    val trackH = 28.dp
    val pad = 3.dp
    val thumbH = trackH - pad * 2
    val thumbW = (thumbH + thumbStretch).coerceAtLeast(thumbH)
    val p = progress.coerceIn(0f, 1f)

    val offTrack = if (isDark) Color(0xFF283247) else Color(0xFFD6DFEE)
    val offBorder = if (isDark) Color.White.copy(alpha = 0.08f) else Color(0xFF1E293B).copy(alpha = 0.08f)
    val onStart = if (isDark) Color(0xFF5D83FF) else Color(0xFF476EF4)
    val onEnd = if (isDark) Color(0xFF7B6BFF) else Color(0xFF6B63F6)

    val clickableModifier = if (onCheckedChange != null) {
        Modifier.toggleable(
            value = checked,
            enabled = enabled,
            role = Role.Switch,
            interactionSource = interactionSource,
            indication = null,
            onValueChange = { next ->
                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onCheckedChange(next)
            },
        )
    } else {
        Modifier
    }

    Box(
        modifier = modifier
            .alpha(if (enabled) 1f else 0.42f)
            .size(width = trackW, height = trackH)
            .clip(CircleShape)
            .then(clickableModifier),
        contentAlignment = Alignment.CenterStart,
    ) {
        Canvas(Modifier.fillMaxSize()) {
            val r = size.height / 2f
            drawRoundRect(
                color = offTrack,
                cornerRadius = CornerRadius(r, r),
            )
            if (p > 0.005f) {
                drawRoundRect(
                    brush = Brush.horizontalGradient(
                        listOf(onStart.copy(alpha = p), onEnd.copy(alpha = p)),
                    ),
                    cornerRadius = CornerRadius(r, r),
                )
                // 顶部柔和内光泽
                drawRoundRect(
                    brush = Brush.verticalGradient(
                        listOf(Color.White.copy(alpha = 0.22f * p), Color.Transparent),
                        startY = 0f,
                        endY = size.height * 0.55f,
                    ),
                    cornerRadius = CornerRadius(r, r),
                )
            }
            val borderAlpha = (1f - p).coerceIn(0f, 1f)
            if (borderAlpha > 0.01f) {
                drawRoundRect(
                    color = offBorder.copy(alpha = offBorder.alpha * borderAlpha),
                    cornerRadius = CornerRadius(r, r),
                    style = Stroke(width = 1.dp.toPx()),
                )
            }
        }
        val density = LocalDensity.current
        val maxTravelPx = with(density) { (trackW - pad * 2 - thumbW).toPx().coerceAtLeast(0f) }
        val offsetX = (with(density) { pad.toPx() } + maxTravelPx * p).roundToInt()
        Box(
            modifier = Modifier
                .offset { IntOffset(offsetX, 0) }
                .size(width = thumbW, height = thumbH)
                .shadow(
                    elevation = if (checked) 3.dp else 1.5.dp,
                    shape = CircleShape,
                    ambientColor = Color(0x331E293B),
                    spotColor = Color(0x441E293B),
                )
                .clip(CircleShape)
                .background(Color.White)
                .border(0.5.dp, Color.White.copy(alpha = 0.9f), CircleShape),
        )
    }
}

data class YunshuSegment(
    val label: String,
    val icon: ImageVector? = null,
)

/**
 * 云枢弹簧滑动分段选择器：选中态通过弹性滑动胶囊丝滑过渡，支持图标 + 单行文字，
 * 复用于远程连接方式（连接码 / 直连 / SSH）、登录方式切换及设置分段选项。
 */
@Composable
fun YunshuSegmentedBar(
    items: List<YunshuSegment>,
    selectedIndex: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    showIcons: Boolean = true,
    height: Dp = 44.dp,
) {
    if (items.isEmpty()) return
    val isDark = LocalAirhandDark.current
    val haptic = LocalHapticFeedback.current
    val clamped = selectedIndex.coerceIn(0, items.lastIndex)
    val slidePos = remember { Animatable(clamped.toFloat()) }
    LaunchedEffect(clamped) {
        slidePos.animateTo(
            targetValue = clamped.toFloat(),
            animationSpec = spring(dampingRatio = 0.78f, stiffness = 420f),
        )
    }
    val trackBg = if (isDark) Color(0xFF1A2233) else Color(0xFFE9EFF9)
    val trackBorder = if (isDark) Color.White.copy(alpha = 0.06f) else Color(0xFF1E293B).copy(alpha = 0.05f)
    val pillBg = if (isDark) Color(0xFF28344E) else Color.White
    val pillBorder = if (isDark) Color.White.copy(alpha = 0.11f) else MaterialTheme.colorScheme.primary.copy(alpha = 0.14f)
    val pad = 4.dp

    BoxWithConstraints(
        modifier = modifier
            .alpha(if (enabled) 1f else 0.55f)
            .fillMaxWidth()
            .height(height)
            .clip(RoundedCornerShape(16.dp))
            .background(trackBg)
            .border(0.75.dp, trackBorder, RoundedCornerShape(16.dp))
            .padding(pad),
    ) {
        val density = LocalDensity.current
        val count = items.size
        val slotWidth = maxWidth / count
        val offsetXPx = with(density) { (slotWidth * slidePos.value.coerceIn(0f, (count - 1).toFloat())).toPx().roundToInt() }

        // 弹性滑动指示胶囊
        Box(
            modifier = Modifier
                .offset { IntOffset(offsetXPx, 0) }
                .width(slotWidth)
                .fillMaxHeight()
                .shadow(
                    elevation = if (isDark) 0.dp else 3.dp,
                    shape = RoundedCornerShape(12.dp),
                    ambientColor = Color(0x1F1E3A8A),
                    spotColor = Color(0x241E3A8A),
                )
                .clip(RoundedCornerShape(12.dp))
                .background(pillBg)
                .border(0.75.dp, pillBorder, RoundedCornerShape(12.dp)),
        )

        Row(modifier = Modifier.fillMaxSize()) {
            items.forEachIndexed { idx, item ->
                val selected = idx == clamped
                val fg by animateColorAsState(
                    targetValue = if (selected) {
                        if (isDark) Color.White else MaterialTheme.colorScheme.primary
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
                    animationSpec = tween(180, easing = FastOutSlowInEasing),
                    label = "segFg",
                )
                val interaction = remember { MutableInteractionSource() }
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxHeight()
                        .clip(RoundedCornerShape(12.dp))
                        .clickable(
                            enabled = enabled,
                            interactionSource = interaction,
                            indication = null,
                        ) {
                            if (idx != clamped) {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                onSelect(idx)
                            }
                        }
                        .padding(horizontal = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(5.dp, Alignment.CenterHorizontally),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (showIcons && item.icon != null) {
                        Icon(item.icon, null, tint = fg, modifier = Modifier.size(15.dp))
                    }
                    Text(
                        item.label,
                        color = fg,
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

/**
 * 6 位控制码输入框：六个格子，只能输入数字，可以粘贴"123 456"这样的文本。
 * 输满 6 位时调用 [onComplete]。
 */
@Composable
fun CodeInput(
    value: String,
    onValueChange: (String) -> Unit,
    onComplete: (String) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    isError: Boolean = false,
    focusRequester: FocusRequester = remember { FocusRequester() },
) {
    val isDark = LocalAirhandDark.current
    var focused by remember { mutableStateOf(false) }
    var tfv by remember { mutableStateOf(TextFieldValue(value, TextRange(value.length))) }
    if (tfv.text != value) tfv = TextFieldValue(value, TextRange(value.length))
    val caretTransition = rememberInfiniteTransition(label = "codeCaret")
    val caretAlpha by caretTransition.animateFloat(
        initialValue = 1f,
        targetValue = 0.15f,
        animationSpec = infiniteRepeatable(
            animation = tween(550, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "codeCaretAlpha",
    )
    BasicTextField(
        value = tfv,
        onValueChange = { v ->
            val digits = v.text.filter { it.isDigit() }.take(6)
            // 和输入框自己的上一个值比（`value` 要等重组才更新）：同一个值只通知一次
            val old = tfv.text
            tfv = TextFieldValue(digits, TextRange(digits.length))
            if (digits != old) {
                onValueChange(digits)
                if (digits.length == 6) onComplete(digits)
            }
        },
        enabled = enabled,
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword, imeAction = ImeAction.Go),
        keyboardActions = KeyboardActions(onGo = { if (value.length == 6) onComplete(value) }),
        cursorBrush = SolidColor(Color.Transparent),
        textStyle = MaterialTheme.typography.bodyLarge.copy(color = Color.Transparent),
        modifier = modifier
            .focusRequester(focusRequester)
            .onFocusChanged { focused = it.isFocused },
        decorationBox = { inner ->
            Box {
                Box(Modifier.size(1.dp)) { inner() }
                Row(horizontalArrangement = Arrangement.spacedBy(7.dp), verticalAlignment = Alignment.CenterVertically) {
                    for (i in 0 until 6) {
                        if (i == 3) {
                            Box(
                                Modifier
                                    .size(5.dp)
                                    .clip(CircleShape)
                                    .background(MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.85f)),
                            )
                        }
                        val c = value.getOrNull(i)
                        val active = i == value.length && enabled && focused
                        val nextUp = i == value.length && enabled && !focused
                        val filled = c != null
                        val targetBorder = when {
                            isError -> MaterialTheme.colorScheme.error.copy(alpha = 0.78f)
                            active -> MaterialTheme.colorScheme.primary
                            filled -> MaterialTheme.colorScheme.primary.copy(alpha = if (isDark) 0.42f else 0.30f)
                            nextUp -> MaterialTheme.colorScheme.primary.copy(alpha = 0.36f)
                            else -> MaterialTheme.colorScheme.outlineVariant.copy(alpha = if (isDark) 0.25f else 0.32f)
                        }
                        val targetFill = when {
                            isError -> MaterialTheme.colorScheme.errorContainer.copy(alpha = 0.38f)
                            active -> if (isDark) Color(0xFF232F48) else Color.White
                            filled -> MaterialTheme.colorScheme.primary.copy(alpha = if (isDark) 0.14f else 0.08f)
                            else -> MaterialTheme.colorScheme.surfaceContainerHigh
                        }
                        val border by animateColorAsState(
                            targetValue = targetBorder,
                            animationSpec = tween(180, easing = FastOutSlowInEasing),
                            label = "codeSlotBorder",
                        )
                        val fill by animateColorAsState(
                            targetValue = targetFill,
                            animationSpec = tween(180, easing = FastOutSlowInEasing),
                            label = "codeSlotFill",
                        )
                        val slotShape = RoundedCornerShape(16.dp)
                        Box(
                            Modifier
                                .weight(1f)
                                .height(60.dp)
                                .then(
                                    if (active && !isDark) {
                                        Modifier.shadow(3.dp, slotShape, ambientColor = Color(0x28476EF4), spotColor = Color(0x33476EF4))
                                    } else {
                                        Modifier
                                    },
                                )
                                .clip(slotShape)
                                .background(fill)
                                .border(if (active || isError) 1.75.dp else 1.dp, border, slotShape),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (c != null) {
                                Text(
                                    c.toString(),
                                    fontFamily = Mono,
                                    fontSize = 26.sp,
                                    fontWeight = FontWeight.Bold,
                                    color = MaterialTheme.colorScheme.onSurface,
                                )
                            } else if (active) {
                                Box(
                                    Modifier
                                        .width(2.dp)
                                        .height(22.dp)
                                        .alpha(caretAlpha)
                                        .clip(CircleShape)
                                        .background(MaterialTheme.colorScheme.primary),
                                )
                            }
                        }
                    }
                }
            }
        },
    )
}

/** 编辑一行文字的对话框。`validate` 返回错误信息（null 表示可以保存） */
@Composable
fun EditTextDialog(
    title: String,
    initial: String,
    onDismiss: () -> Unit,
    onSave: (String) -> Unit,
    label: String? = null,
    supporting: String? = null,
    placeholder: String? = null,
    validate: (String) -> String? = { null },
    singleLine: Boolean = true,
    keyboardType: KeyboardType = KeyboardType.Text,
) {
    var text by remember { mutableStateOf(TextFieldValue(initial, TextRange(initial.length))) }
    val error = validate(text.text)
    val focus = remember { FocusRequester() }
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(26.dp),
        title = { Text(title) },
        text = {
            Column {
                OutlinedTextField(
                    value = text,
                    onValueChange = { text = it },
                    label = label?.let { { Text(it) } },
                    placeholder = placeholder?.let { { Text(it) } },
                    singleLine = singleLine,
                    isError = error != null,
                    supportingText = (error ?: supporting)?.let { { Text(it) } },
                    shape = RoundedCornerShape(16.dp),
                    colors = OutlinedTextFieldDefaults.colors(
                        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                        focusedContainerColor = MaterialTheme.colorScheme.surfaceContainer,
                        unfocusedBorderColor = Color.Transparent,
                        focusedBorderColor = MaterialTheme.colorScheme.primary.copy(alpha = 0.55f),
                    ),
                    keyboardOptions = KeyboardOptions(keyboardType = keyboardType, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { if (error == null) onSave(text.text) }),
                    modifier = Modifier.fillMaxWidth().focusRequester(focus),
                )
            }
            // 打开时让输入框拿到焦点（弹出键盘）。要放在对话框自己的内容里：对话框是另一个窗口，它的内容挂上之前
            // focus 还没有对应的输入框，在外面请求的话 Compose 1.7 直接抛 IllegalStateException
            // （FocusRequester is not initialized），应用闪退。标准 Android 上对话框的窗口一般赶在前面挂上，
            // 别的系统上不一定（怀疑是第一次连接、弹出配对码对话框时偶尔闪退的原因）
            LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
        },
        confirmButton = {
            TextButton(onClick = { onSave(text.text) }, enabled = error == null) { Text(stringResource(R.string.save)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}

@Composable
fun ConfirmDialog(
    title: String,
    text: String,
    confirm: String,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
    destructive: Boolean = false,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(26.dp),
        title = { Text(title) },
        text = { Text(text) },
        confirmButton = {
            TextButton(onClick = onConfirm) {
                Text(confirm, color = if (destructive) MaterialTheme.colorScheme.error else Color.Unspecified)
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}

/** 单选列表对话框 */
@Composable
fun <T> ChoiceDialog(
    title: String,
    options: List<T>,
    selected: T,
    label: @Composable (T) -> Unit,
    onDismiss: () -> Unit,
    onSelect: (T) -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(26.dp),
        title = { Text(title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                options.forEach { o ->
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(12.dp))
                            .clickable { onSelect(o) }
                            .padding(vertical = 10.dp, horizontal = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        androidx.compose.material3.RadioButton(selected = o == selected, onClick = { onSelect(o) })
                        Spacer(Modifier.width(8.dp))
                        Box(Modifier.weight(1f)) { label(o) }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.close)) } },
    )
}

