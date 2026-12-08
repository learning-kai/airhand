package app.airhand.android.ui.session

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.widget.Toast
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.VolumeOff
import androidx.compose.material.icons.automirrored.outlined.VolumeUp
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.ExpandLess
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.LinkOff
import androidx.compose.material.icons.outlined.Monitor
import androidx.compose.material.icons.outlined.Mouse
import androidx.compose.material.icons.outlined.PictureInPictureAlt
import androidx.compose.material.icons.outlined.PowerSettingsNew
import androidx.compose.material.icons.outlined.SportsEsports
import androidx.compose.material.icons.outlined.StayCurrentLandscape
import androidx.compose.material.icons.outlined.StayCurrentPortrait
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.airhand.android.R
import app.airhand.android.controller.RemoteSession
import app.airhand.android.controller.VideoDecoder
import app.airhand.android.core.Code
import app.airhand.android.core.Codec
import app.airhand.android.core.OsKind
import app.airhand.android.core.Preset
import app.airhand.android.core.PrivacyState
import app.airhand.android.data.Settings
import app.airhand.android.ui.hudPathLabelRes
import java.util.Locale
import kotlin.math.ln
import kotlin.math.pow
import kotlin.math.roundToInt

private val GlassSurface = Color(0xD8181A21)
private val GlassDrawer = Color(0xE616181F)
private val GlassCard = Color(0xA80D0F15)
private val GlassBorder = Color(0x22FFFFFF)
private val GlassBorderSoft = Color(0x14FFFFFF)
private val AccentBlue = Color(0xFF4DA3FF)
private val GoodGreen = Color(0xFF34D399)
private val WarnAmber = Color(0xFFF6CF87)
private val BadRed = Color(0xFFEF5350)
private val TextPrimary = Color(0xFFF4F6FB)
private val TextSecondary = Color(0xB8DCE3F0)
private val TextMuted = Color(0x80B8C3D8)

private const val HUD_MIN_KBPS = 1_000
private const val HUD_MAX_KBPS = 200_000

private fun hudKbpsToSlider(kbps: Int): Float {
    val clamped = kbps.coerceIn(HUD_MIN_KBPS, HUD_MAX_KBPS).toDouble()
    return (ln(clamped / HUD_MIN_KBPS) / ln(HUD_MAX_KBPS.toDouble() / HUD_MIN_KBPS)).toFloat().coerceIn(0f, 1f)
}

private fun hudSliderToKbps(t: Float): Int {
    val raw = HUD_MIN_KBPS * (HUD_MAX_KBPS.toDouble() / HUD_MIN_KBPS).pow(t.coerceIn(0f, 1f).toDouble())
    val step = when {
        raw < 10_000 -> 500
        raw < 50_000 -> 2_000
        else -> 5_000
    }
    return ((raw / step).roundToInt() * step).coerceIn(HUD_MIN_KBPS, HUD_MAX_KBPS)
}

private fun hudFormatBitrate(kbps: Int): String =
    if (kbps % 1000 == 0) "${kbps / 1000} Mbps" else "%.1f Mbps".format(Locale.US, kbps / 1000.0)

/**
 * 安卓平板 / 手机远控会话 Quiet Luxury 暗色毛玻璃悬浮 HUD：
 * 1. 顶部居中遥测胶囊（状态点 · 主机名 · 链路延迟 · 帧率 · 编码徽章 · 刷新率徽章 · 安全校验）
 * 2. 右上悬浮快捷操作胶囊（键盘、声音、防窥黑屏、控制抽屉）
 * 3. 右侧边缘竖向拉手 + 全高暗色毛玻璃控制抽屉（实时延迟波形图、画质预设分段条、码率滑块、快速开关、安全配置、折叠专业设置）
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun TabletSessionHud(
    session: RemoteSession,
    hostName: String,
    os: OsKind,
    settings: Settings,
    landscape: Boolean,
    displayHz: Float,
    hideTopBarForIme: Boolean,
    drawerOpen: Boolean,
    onDrawerOpenChange: (Boolean) -> Unit,
    onToggleStats: () -> Unit,
    onKeyboard: () -> Unit,
    onRotate: () -> Unit,
    onUpdateSettings: ((Settings) -> Settings) -> Unit,
    onOpenSubMenu: (String) -> Unit,
    onDisconnect: () -> Unit,
) {
    val ctx = LocalContext.current
    val stats by session.stats.collectAsState()
    val encoder by session.encoder.collectAsState()
    val decoder by session.decoderStats.collectAsState()
    val quality by session.quality.collectAsState()
    val audioOn by session.audioOn.collectAsState()
    val privacy by session.privacyState.collectAsState()
    val viewOnlyOn by session.viewOnlyState.collectAsState()
    val safety by session.safety.collectAsState()
    val hello by session.hello.collectAsState()

    val topBarHidden = settings.tabletTopBarHidden
    var proExpanded by rememberSaveable { mutableStateOf(false) }
    val rttHistory = remember { mutableStateListOf<Float>() }

    val rttMs = stats?.rttMs
    LaunchedEffect(rttMs, stats?.fps) {
        if (rttMs != null && rttMs.isFinite() && rttMs >= 0f) {
            rttHistory.add(rttMs)
            if (rttHistory.size > 48) {
                rttHistory.removeAt(0)
            }
        }
    }

    val title = hostName.ifBlank { Code.format(session.code) }
    val pathText = stats?.let { stringResource(hudPathLabelRes(it)) } ?: "P2P"
    val rttInt = rttMs?.roundToInt()
    val rttAvg = if (rttHistory.isNotEmpty()) {
        (rttHistory.sum() / rttHistory.size).roundToInt()
    } else {
        rttInt
    }
    val rttColor = when {
        rttInt == null -> TextSecondary
        rttInt < 60 -> GoodGreen
        rttInt < 150 -> WarnAmber
        else -> BadRed
    }
    val actualFps = (decoder?.renderedFps ?: stats?.fps)?.roundToInt()
    val codecLabel = (decoder?.codec ?: encoder?.codec ?: quality.codec).label
    val hzInt = if (displayHz > 0f) displayHz.roundToInt() else (stats?.targetFps ?: quality.fps)

    Box(Modifier.fillMaxSize()) {
        // 顶部悬浮双胶囊（居中遥测 + 右上快捷操作）
        AnimatedVisibility(
            visible = !topBarHidden && !hideTopBarForIme,
            enter = slideInVertically(tween(220, easing = FastOutSlowInEasing)) { -it } + fadeIn(tween(180)),
            exit = slideOutVertically(tween(180, easing = FastOutSlowInEasing)) { -it } + fadeOut(tween(140)),
            modifier = Modifier
                .align(Alignment.TopCenter)
                .fillMaxWidth()
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .padding(top = 8.dp, start = 12.dp, end = 12.dp),
        ) {
            Box(Modifier.fillMaxWidth()) {
                // 居中悬浮遥测胶囊
                Surface(
                    shape = CircleShape,
                    color = GlassSurface,
                    border = BorderStroke(1.dp, GlassBorder),
                    shadowElevation = 10.dp,
                    modifier = Modifier
                        .align(Alignment.Center)
                        .height(38.dp)
                        .widthIn(max = 560.dp)
                        .clickable { onToggleStats() },
                ) {
                    Row(
                        Modifier.padding(horizontal = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Box(
                            Modifier
                                .size(7.dp)
                                .clip(CircleShape)
                                .background(GoodGreen),
                        )
                        Text(
                            text = title,
                            color = TextPrimary,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.widthIn(max = 120.dp),
                        )
                        Text("·", color = TextMuted, fontSize = 12.sp)
                        Text(
                            text = if (rttInt != null) "$pathText ${rttInt}ms" else pathText,
                            color = rttColor,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                        )
                        if (actualFps != null) {
                            Text("·", color = TextMuted, fontSize = 12.sp)
                            Text(
                                text = "${actualFps}fps",
                                color = TextSecondary,
                                fontSize = 12.sp,
                                maxLines = 1,
                            )
                        }
                        HudBadge(
                            text = codecLabel,
                            bg = Color(0x2E3898FF),
                            border = Color(0x5C60AEFF),
                            fg = Color(0xFFA8D3FF),
                        )
                        HudBadge(
                            text = "${hzInt}Hz",
                            bg = Color(0x24F5B94C),
                            border = Color(0x52F5B94C),
                            fg = WarnAmber,
                        )
                        if (safety != null) {
                            Box(
                                Modifier
                                    .width(1.dp)
                                    .height(14.dp)
                                    .background(GlassBorder),
                            )
                            Icon(
                                imageVector = Icons.Outlined.CheckCircle,
                                contentDescription = null,
                                tint = GoodGreen,
                                modifier = Modifier.size(15.dp),
                            )
                        }
                    }
                }

                // 右上快捷操作胶囊（宽屏 / 横屏下显示在右侧）
                if (landscape) {
                    Surface(
                        shape = RoundedCornerShape(13.dp),
                        color = GlassSurface,
                        border = BorderStroke(1.dp, GlassBorder),
                        shadowElevation = 10.dp,
                        modifier = Modifier
                            .align(Alignment.CenterEnd)
                            .height(38.dp),
                    ) {
                        Row(
                            Modifier.padding(horizontal = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            HudCapsuleIconBtn(
                                icon = Icons.Outlined.Keyboard,
                                desc = stringResource(R.string.menu_keyboard),
                                active = false,
                                onClick = onKeyboard,
                            )
                            HudCapsuleIconBtn(
                                icon = if (audioOn) Icons.AutoMirrored.Outlined.VolumeUp else Icons.AutoMirrored.Outlined.VolumeOff,
                                desc = stringResource(if (audioOn) R.string.menu_sound_on else R.string.menu_sound_off),
                                active = audioOn,
                                onClick = { session.setAudio(!audioOn) },
                            )
                            if (privacy != null) {
                                HudCapsuleIconBtn(
                                    icon = Icons.Outlined.VisibilityOff,
                                    desc = stringResource(R.string.privacy_toggle),
                                    active = privacy?.active == true,
                                    enabled = privacy?.usable == true,
                                    onClick = { session.setPrivacy(privacy?.active != true) },
                                )
                            }
                            HudCapsuleIconBtn(
                                icon = Icons.Outlined.Tune,
                                desc = stringResource(R.string.menu),
                                active = drawerOpen,
                                onClick = { onDrawerOpenChange(!drawerOpen) },
                            )
                        }
                    }
                }
            }
        }

        // 抽屉展开时的轻柔暗角点击收起层
        if (drawerOpen) {
            Box(
                Modifier
                    .fillMaxSize()
                    .background(Color.Black.copy(alpha = 0.24f))
                    .clickable(
                        indication = null,
                        interactionSource = remember { MutableInteractionSource() },
                    ) { onDrawerOpenChange(false) },
            )
        }

        // 右侧边缘竖向拉手（随抽屉平滑位移）
        val drawerWidth = 304.dp
        val handleEndPadding by animateDpAsState(
            targetValue = if (drawerOpen) drawerWidth + 12.dp else 0.dp,
            animationSpec = spring(
                dampingRatio = Spring.DampingRatioNoBouncy,
                stiffness = Spring.StiffnessMediumLow,
            ),
            label = "rightGrabOffset",
        )
        Box(
            Modifier
                .align(Alignment.CenterEnd)
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .padding(end = handleEndPadding)
                .size(width = 20.dp, height = 76.dp)
                .clip(RoundedCornerShape(topStart = 12.dp, bottomStart = 12.dp))
                .background(GlassSurface)
                .border(
                    1.dp,
                    GlassBorder,
                    RoundedCornerShape(topStart = 12.dp, bottomStart = 12.dp),
                )
                .clickable { onDrawerOpenChange(!drawerOpen) },
            contentAlignment = Alignment.Center,
        ) {
            Box(
                Modifier
                    .size(width = 3.5.dp, height = 28.dp)
                    .clip(CircleShape)
                    .background(Color.White.copy(alpha = if (drawerOpen) 0.82f else 0.50f)),
            )
        }

        // 右侧全高暗色毛玻璃控制抽屉
        AnimatedVisibility(
            visible = drawerOpen,
            enter = slideInHorizontally(
                animationSpec = spring(
                    dampingRatio = Spring.DampingRatioNoBouncy,
                    stiffness = Spring.StiffnessMediumLow,
                ),
            ) { it } + fadeIn(tween(180)),
            exit = slideOutHorizontally(tween(200, easing = FastOutSlowInEasing)) { it } + fadeOut(tween(140)),
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .padding(top = 10.dp, bottom = 10.dp, end = 10.dp)
                .width(drawerWidth)
                .fillMaxHeight(),
        ) {
            Surface(
                shape = RoundedCornerShape(22.dp),
                color = GlassDrawer,
                border = BorderStroke(1.dp, GlassBorder),
                shadowElevation = 18.dp,
                modifier = Modifier
                    .fillMaxSize()
                    .clickable(
                        indication = null,
                        interactionSource = remember { MutableInteractionSource() },
                    ) {},
            ) {
                Column(Modifier.fillMaxSize()) {
                    // 顶部品牌与连接状态头
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text(
                                text = "AirHand",
                                color = TextPrimary,
                                fontSize = 17.sp,
                                fontWeight = FontWeight.Bold,
                            )
                            Surface(
                                shape = CircleShape,
                                color = Color(0x2434D399),
                                border = BorderStroke(1.dp, Color(0x4D34D399)),
                            ) {
                                Row(
                                    Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                                ) {
                                    Box(
                                        Modifier
                                            .size(6.dp)
                                            .clip(CircleShape)
                                            .background(GoodGreen),
                                    )
                                    Text(
                                        text = "$pathText 已连接",
                                        color = Color(0xFF9BF2BE),
                                        fontSize = 11.sp,
                                        fontWeight = FontWeight.Medium,
                                    )
                                }
                            }
                        }
                        Box(
                            Modifier
                                .size(32.dp)
                                .clip(RoundedCornerShape(9.dp))
                                .background(Color(0x24EF5350))
                                .clickable {
                                    onDrawerOpenChange(false)
                                    onDisconnect()
                                },
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                imageVector = Icons.Outlined.LinkOff,
                                contentDescription = stringResource(R.string.disconnect),
                                tint = BadRed,
                                modifier = Modifier.size(17.dp),
                            )
                        }
                    }

                    HorizontalDivider(color = GlassBorderSoft)

                    // 主体滚动区
                    Column(
                        Modifier
                            .weight(1f)
                            .verticalScroll(rememberScrollState())
                            .padding(horizontal = 15.dp, vertical = 13.dp),
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        // 1. 实时延迟波形卡片
                        Surface(
                            shape = RoundedCornerShape(14.dp),
                            color = GlassCard,
                            border = BorderStroke(1.dp, GlassBorderSoft),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(
                                Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Row(
                                    Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        text = "画质与性能",
                                        color = TextPrimary,
                                        fontSize = 12.sp,
                                        fontWeight = FontWeight.SemiBold,
                                    )
                                    Text(
                                        text = if (rttAvg != null) "${rttAvg}ms avg" else "— ms",
                                        color = rttColor,
                                        fontSize = 12.sp,
                                        fontWeight = FontWeight.SemiBold,
                                    )
                                }
                                LatencySparklineCanvas(
                                    points = rttHistory,
                                    fallback = rttMs,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .height(58.dp),
                                )
                                Row(
                                    Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                ) {
                                    Text(
                                        text = actualFps?.let { "$it fps" } ?: "— fps",
                                        color = TextMuted,
                                        fontSize = 11.sp,
                                    )
                                    Text(
                                        text = stats?.kbps?.takeIf { it > 0f }?.let {
                                            if (it >= 1000f) "%.1f Mbps".format(Locale.US, it / 1000f) else "${it.roundToInt()} kbps"
                                        } ?: hudFormatBitrate(quality.kbps),
                                        color = TextMuted,
                                        fontSize = 11.sp,
                                    )
                                    Text(
                                        text = decoder?.decodeP50Ms?.let { "dec %.1fms".format(Locale.US, it) } ?: codecLabel,
                                        color = TextMuted,
                                        fontSize = 11.sp,
                                    )
                                }
                            }
                        }

                        // 2. 画质预设分段条 + 码率滑块
                        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            val activePreset = Preset.matchClarity(quality)
                            Row(
                                Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text("画质预设", color = TextSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                                Text(
                                    text = codecLabel,
                                    color = AccentBlue,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.Medium,
                                )
                            }
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(11.dp))
                                    .background(GlassCard)
                                    .border(1.dp, GlassBorderSoft, RoundedCornerShape(11.dp))
                                    .padding(3.dp),
                                horizontalArrangement = Arrangement.spacedBy(3.dp),
                            ) {
                                val quickPresets = listOf(
                                    Triple(Preset.SMOOTH, "流畅", activePreset == Preset.SAVER || activePreset == Preset.BALANCED || activePreset == Preset.SMOOTH),
                                    Triple(Preset.HD, "高清", activePreset == Preset.HD),
                                    Triple(Preset.EXTREME, "原画 120Hz", activePreset == Preset.NATIVE || activePreset == Preset.ULTRA || activePreset == Preset.EXTREME),
                                )
                                quickPresets.forEach { (preset, label, selected) ->
                                    Box(
                                        Modifier
                                            .weight(1f)
                                            .height(31.dp)
                                            .clip(RoundedCornerShape(8.dp))
                                            .background(if (selected) Color(0x26FFFFFF) else Color.Transparent)
                                            .border(
                                                width = if (selected) 1.dp else 0.dp,
                                                color = if (selected) Color(0x8C60AEFF) else Color.Transparent,
                                                shape = RoundedCornerShape(8.dp),
                                            )
                                            .clickable {
                                                session.setQuality(preset.quality(quality.codec, quality.hdr))
                                            },
                                        contentAlignment = Alignment.Center,
                                    ) {
                                        Text(
                                            text = label,
                                            color = if (selected) TextPrimary else TextSecondary,
                                            fontSize = 11.5.sp,
                                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                            maxLines = 1,
                                        )
                                    }
                                }
                            }

                            var sliderPos by remember(quality.kbps) { mutableFloatStateOf(hudKbpsToSlider(quality.kbps)) }
                            val previewKbps = hudSliderToKbps(sliderPos)
                            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Row(
                                    Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(stringResource(R.string.quality_bitrate), color = TextSecondary, fontSize = 12.sp)
                                    Text(
                                        text = hudFormatBitrate(previewKbps),
                                        color = TextPrimary,
                                        fontSize = 12.sp,
                                        fontWeight = FontWeight.SemiBold,
                                    )
                                }
                                Slider(
                                    value = sliderPos,
                                    onValueChange = { sliderPos = it },
                                    onValueChangeFinished = {
                                        val target = hudSliderToKbps(sliderPos)
                                        if (target != quality.kbps) {
                                            session.setQuality(quality.copy(kbps = target))
                                        }
                                    },
                                    valueRange = 0f..1f,
                                    colors = SliderDefaults.colors(
                                        thumbColor = Color.White,
                                        activeTrackColor = AccentBlue,
                                        inactiveTrackColor = Color(0x28FFFFFF),
                                    ),
                                )
                            }
                        }

                        // 2.5 常用快捷入口：将文件快传置顶为高频一级功能（保留右侧悬浮抽屉原有暗色磨砂风格）
                        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            Text("常用功能", color = TextSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                            Row(
                                Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Surface(
                                    onClick = {
                                        onDrawerOpenChange(false)
                                        onOpenSubMenu("DROP")
                                    },
                                    shape = RoundedCornerShape(12.dp),
                                    color = Color(0x2E4DA3FF),
                                    border = BorderStroke(1.dp, Color(0x664DA3FF)),
                                    modifier = Modifier.weight(1f),
                                ) {
                                    Row(
                                        Modifier.padding(horizontal = 10.dp, vertical = 10.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.Center,
                                    ) {
                                        Icon(
                                            imageVector = Icons.Outlined.Description,
                                            contentDescription = null,
                                            tint = AccentBlue,
                                            modifier = Modifier.size(16.dp),
                                        )
                                        Spacer(Modifier.width(6.dp))
                                        Text(
                                            text = stringResource(R.string.cat_drop),
                                            color = TextPrimary,
                                            fontSize = 12.5.sp,
                                            fontWeight = FontWeight.SemiBold,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                }
                                if (os != OsKind.ANDROID && os != OsKind.IOS) {
                                    Surface(
                                        onClick = {
                                            onDrawerOpenChange(false)
                                            onOpenSubMenu("EXPLORER")
                                        },
                                        shape = RoundedCornerShape(12.dp),
                                        color = GlassCard,
                                        border = BorderStroke(1.dp, GlassBorderSoft),
                                        modifier = Modifier.weight(1f),
                                    ) {
                                        Row(
                                            Modifier.padding(horizontal = 10.dp, vertical = 10.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.Center,
                                        ) {
                                            Icon(
                                                imageVector = Icons.Outlined.FolderOpen,
                                                contentDescription = null,
                                                tint = TextPrimary,
                                                modifier = Modifier.size(16.dp),
                                            )
                                            Spacer(Modifier.width(6.dp))
                                            Text(
                                                text = stringResource(R.string.explorer_title),
                                                color = TextPrimary,
                                                fontSize = 12.5.sp,
                                                fontWeight = FontWeight.Medium,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                }
                            }
                        }

                        // 3. 快速开关组
                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text("快速开关", color = TextSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                            Spacer(Modifier.height(2.dp))
                            HudToggleRow(
                                icon = if (audioOn) Icons.AutoMirrored.Outlined.VolumeUp else Icons.AutoMirrored.Outlined.VolumeOff,
                                label = "声音同步",
                                checked = audioOn,
                                onCheckedChange = { session.setAudio(it) },
                            )
                            if (privacy != null) {
                                HudToggleRow(
                                    icon = Icons.Outlined.VisibilityOff,
                                    label = "防窥黑屏",
                                    checked = privacy?.active == true,
                                    enabled = privacy?.usable == true,
                                    onCheckedChange = { session.setPrivacy(it) },
                                )
                            }
                            HudToggleRow(
                                icon = Icons.Outlined.Visibility,
                                label = stringResource(R.string.view_only_toggle),
                                checked = viewOnlyOn,
                                onCheckedChange = { next ->
                                    session.setViewOnly(next)
                                    Toast.makeText(
                                        ctx,
                                        if (next) R.string.view_only_on else R.string.view_only_off,
                                        Toast.LENGTH_SHORT,
                                    ).show()
                                },
                            )
                            HudToggleRow(
                                icon = Icons.Outlined.PictureInPictureAlt,
                                label = "平板小窗 PiP",
                                checked = settings.tabletAutoPip,
                                onCheckedChange = { v -> onUpdateSettings { it.copy(tabletAutoPip = v) } },
                            )
                            HudToggleRow(
                                icon = Icons.Outlined.Monitor,
                                label = "顶部悬浮栏隐藏",
                                checked = topBarHidden,
                                onCheckedChange = { v -> onUpdateSettings { it.copy(tabletTopBarHidden = v) } },
                            )
                        }

                        // 4. 安全分享与会话校验卡片
                        Surface(
                            shape = RoundedCornerShape(14.dp),
                            color = GlassCard,
                            border = BorderStroke(1.dp, GlassBorderSoft),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(
                                Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Outlined.CheckCircle,
                                        contentDescription = null,
                                        tint = GoodGreen,
                                        modifier = Modifier.size(15.dp),
                                    )
                                    Text(
                                        text = safety?.let { "E2EE 安全码 · $it" } ?: "端到端加密会话",
                                        color = Color(0xFF9BF2BE),
                                        fontSize = 12.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                val formattedCode = Code.format(session.code)
                                Row(
                                    Modifier
                                        .fillMaxWidth()
                                        .clip(RoundedCornerShape(9.dp))
                                        .background(Color(0x12FFFFFF))
                                        .border(1.dp, GlassBorderSoft, RoundedCornerShape(9.dp))
                                        .clickable {
                                            val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                                            cm?.setPrimaryClip(ClipData.newPlainText("AirHand Code", formattedCode))
                                            Toast.makeText(ctx, formattedCode, Toast.LENGTH_SHORT).show()
                                        }
                                        .padding(horizontal = 10.dp, vertical = 8.dp),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        text = "设备码  $formattedCode",
                                        color = TextSecondary,
                                        fontSize = 12.sp,
                                        fontFamily = FontFamily.Monospace,
                                    )
                                    Icon(
                                        imageVector = Icons.Outlined.ContentCopy,
                                        contentDescription = stringResource(R.string.copy),
                                        tint = TextSecondary,
                                        modifier = Modifier.size(15.dp),
                                    )
                                }
                            }
                        }

                        // 5. 折叠专业设置与完整子菜单入口
                        HorizontalDivider(color = GlassBorderSoft)
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable { proExpanded = !proExpanded }
                                .padding(vertical = 4.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = "专业设置与更多功能",
                                color = TextSecondary,
                                fontSize = 12.5.sp,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Icon(
                                imageVector = if (proExpanded) Icons.Outlined.ExpandLess else Icons.Outlined.ExpandMore,
                                contentDescription = null,
                                tint = TextSecondary,
                                modifier = Modifier.size(18.dp),
                            )
                        }

                        if (proExpanded) {
                            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                                // 帧率微调
                                Text(stringResource(R.string.quality_fps), color = TextMuted, fontSize = 11.5.sp)
                                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                    listOf(30, 60, 90, 120).forEach { fps ->
                                        FilterChip(
                                            selected = quality.fps == fps,
                                            onClick = { session.setQuality(quality.copy(fps = fps)) },
                                            label = { Text("${fps}fps", fontSize = 11.5.sp) },
                                            colors = FilterChipDefaults.filterChipColors(
                                                selectedContainerColor = Color(0x334DA3FF),
                                                selectedLabelColor = TextPrimary,
                                                labelColor = TextSecondary,
                                            ),
                                        )
                                    }
                                }

                                // 编码器切换
                                Text(stringResource(R.string.codec), color = TextMuted, fontSize = 11.5.sp)
                                val hostCodecs = hello?.codecs ?: listOf(Codec.H264)
                                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                    Codec.PRIORITY.reversed().forEach { c ->
                                        val ok = c in hostCodecs && c in VideoDecoder.decodable
                                        FilterChip(
                                            selected = quality.codec == c,
                                            enabled = ok,
                                            onClick = { session.setQuality(quality.copy(codec = c)) },
                                            label = { Text(c.label, fontSize = 11.5.sp) },
                                            colors = FilterChipDefaults.filterChipColors(
                                                selectedContainerColor = Color(0x334DA3FF),
                                                selectedLabelColor = TextPrimary,
                                                labelColor = TextSecondary,
                                            ),
                                        )
                                    }
                                }

                                HudToggleRow(
                                    icon = Icons.Outlined.Tune,
                                    label = stringResource(R.string.quality_adaptive),
                                    checked = quality.adaptive,
                                    onCheckedChange = { v -> session.setQuality(quality.copy(adaptive = v)) },
                                )
                                HudToggleRow(
                                    icon = Icons.Outlined.Monitor,
                                    label = stringResource(R.string.quality_hdr),
                                    checked = quality.hdr,
                                    onCheckedChange = { v -> session.setHdr(v) },
                                )

                                // 保留全部原高级子页面入口（零功能丢失）
                                HorizontalDivider(color = GlassBorderSoft)
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    HudQuickActionChip(Icons.Outlined.Monitor, stringResource(R.string.cat_display_audio)) {
                                        onDrawerOpenChange(false)
                                        onOpenSubMenu("DISPLAY_AUDIO")
                                    }
                                    HudQuickActionChip(Icons.Outlined.Mouse, stringResource(R.string.cat_mouse_touch)) {
                                        onDrawerOpenChange(false)
                                        onOpenSubMenu("MOUSE_TOUCH")
                                    }
                                    HudQuickActionChip(Icons.Outlined.Keyboard, stringResource(R.string.cat_keyboard)) {
                                        onDrawerOpenChange(false)
                                        onOpenSubMenu("KEYBOARD")
                                    }
                                    HudQuickActionChip(Icons.Outlined.Description, stringResource(R.string.cat_drop)) {
                                        onDrawerOpenChange(false)
                                        onOpenSubMenu("DROP")
                                    }
                                    if (os != OsKind.ANDROID && os != OsKind.IOS) {
                                        HudQuickActionChip(Icons.Outlined.FolderOpen, stringResource(R.string.explorer_title)) {
                                            onDrawerOpenChange(false)
                                            onOpenSubMenu("EXPLORER")
                                        }
                                        HudQuickActionChip(Icons.Outlined.Terminal, stringResource(R.string.terminal_title)) {
                                            onDrawerOpenChange(false)
                                            onOpenSubMenu("TERMINAL")
                                        }
                                        HudQuickActionChip(Icons.Outlined.SportsEsports, stringResource(R.string.cat_on_screen_keys)) {
                                            onDrawerOpenChange(false)
                                            onOpenSubMenu("ON_SCREEN_KEYS")
                                        }
                                    }
                                    if (os == OsKind.WINDOWS) {
                                        HudQuickActionChip(Icons.Outlined.PowerSettingsNew, stringResource(R.string.power_menu)) {
                                            onDrawerOpenChange(false)
                                            onOpenSubMenu("POWER")
                                        }
                                    }
                                    HudQuickActionChip(
                                        if (landscape) Icons.Outlined.StayCurrentPortrait else Icons.Outlined.StayCurrentLandscape,
                                        stringResource(if (landscape) R.string.menu_to_portrait else R.string.menu_to_landscape),
                                    ) {
                                        onDrawerOpenChange(false)
                                        onRotate()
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

@Composable
private fun HudBadge(text: String, bg: Color, border: Color, fg: Color) {
    Box(
        Modifier
            .height(20.dp)
            .clip(RoundedCornerShape(6.dp))
            .background(bg)
            .border(1.dp, border, RoundedCornerShape(6.dp))
            .padding(horizontal = 6.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = text,
            color = fg,
            fontSize = 10.5.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
        )
    }
}

@Composable
private fun HudCapsuleIconBtn(
    icon: ImageVector,
    desc: String,
    active: Boolean,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    Box(
        Modifier
            .size(30.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(if (active) Color(0x284DA3FF) else Color.Transparent)
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = desc,
            tint = when {
                !enabled -> TextMuted
                active -> AccentBlue
                else -> TextSecondary
            },
            modifier = Modifier.size(16.dp),
        )
    }
}

@Composable
private fun HudToggleRow(
    icon: ImageVector,
    label: String,
    checked: Boolean,
    enabled: Boolean = true,
    onCheckedChange: (Boolean) -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(enabled = enabled) { onCheckedChange(!checked) }
            .padding(vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(9.dp),
            modifier = Modifier.weight(1f),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = if (enabled) TextSecondary else TextMuted,
                modifier = Modifier.size(17.dp),
            )
            Text(
                text = label,
                color = if (enabled) TextPrimary else TextMuted,
                fontSize = 13.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Switch(
            checked = checked,
            enabled = enabled,
            onCheckedChange = onCheckedChange,
            colors = SwitchDefaults.colors(
                checkedThumbColor = Color.White,
                checkedTrackColor = GoodGreen,
                uncheckedThumbColor = Color(0xFFD0D7E6),
                uncheckedTrackColor = Color(0x26FFFFFF),
                uncheckedBorderColor = Color(0x24FFFFFF),
            ),
        )
    }
}

@Composable
private fun HudQuickActionChip(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
) {
    Row(
        Modifier
            .clip(RoundedCornerShape(9.dp))
            .background(Color(0x14FFFFFF))
            .border(1.dp, GlassBorderSoft, RoundedCornerShape(9.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 9.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Icon(icon, contentDescription = null, tint = TextSecondary, modifier = Modifier.size(14.dp))
        Text(label, color = TextPrimary, fontSize = 11.5.sp, maxLines = 1)
    }
}

@Composable
private fun LatencySparklineCanvas(
    points: List<Float>,
    fallback: Float?,
    modifier: Modifier = Modifier,
) {
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        if (w <= 2f || h <= 2f) return@Canvas

        // 两条柔和参考横线
        for (i in 1..2) {
            val y = h * i / 3f
            drawLine(
                color = Color.White.copy(alpha = 0.06f),
                start = Offset(0f, y),
                end = Offset(w, y),
                strokeWidth = 1f,
            )
        }

        val data = when {
            points.size >= 2 -> points
            fallback != null -> listOf(fallback, fallback)
            else -> return@Canvas
        }
        val maxVal = (data.maxOrNull() ?: 20f).coerceAtLeast(20f) * 1.2f
        val padTop = 8f
        val padBot = 5f
        val usableH = (h - padTop - padBot).coerceAtLeast(1f)

        val coords = data.mapIndexed { idx, v ->
            val x = (idx.toFloat() / (data.size - 1).coerceAtLeast(1)) * w
            val y = padTop + usableH - (v.coerceAtLeast(0f) / maxVal) * usableH
            Offset(x, y)
        }

        val strokePath = Path().apply {
            moveTo(coords[0].x, coords[0].y)
            for (i in 1 until coords.size) {
                val p = coords[i - 1]
                val c = coords[i]
                val mx = (p.x + c.x) / 2f
                quadraticTo(p.x, p.y, mx, (p.y + c.y) / 2f)
            }
            lineTo(coords.last().x, coords.last().y)
        }

        val fillPath = Path().apply {
            addPath(strokePath)
            lineTo(coords.last().x, h)
            lineTo(coords[0].x, h)
            close()
        }

        drawPath(
            path = fillPath,
            brush = Brush.verticalGradient(
                colors = listOf(AccentBlue.copy(alpha = 0.30f), Color.Transparent),
                startY = padTop,
                endY = h,
            ),
        )
        drawPath(
            path = strokePath,
            color = AccentBlue,
            style = Stroke(width = 2.4f, cap = StrokeCap.Round, join = StrokeJoin.Round),
        )
        drawCircle(
            color = Color(0xFF93C8FF),
            radius = 3.5f,
            center = coords.last(),
        )
    }
}
