package app.airhand.android.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.airhand.android.core.OsKind
import app.airhand.android.ui.theme.Brand
import app.airhand.android.ui.theme.LocalAirhandDark

enum class DeviceHardwareKind {
    WORKSTATION,
    LAPTOP,
    TABLET,
    PHONE,
    PI,
    TV,
}

fun inferDeviceHardwareKind(os: String?, name: String? = null): DeviceHardwareKind {
    val n = name.orEmpty().lowercase()
    val k = OsKind.of(os)
    if (n.contains("tv") || n.contains("电视") || n.contains("box") || n.contains("盒子")) return DeviceHardwareKind.TV
    if (n.contains("pad") || n.contains("tab") || n.contains("平板")) return DeviceHardwareKind.TABLET
    if (k == OsKind.ANDROID || k == OsKind.IOS) return DeviceHardwareKind.PHONE
    if (k == OsKind.MAC) {
        return if (n.contains("mini") || n.contains("studio") || n.contains("imac")) {
            DeviceHardwareKind.WORKSTATION
        } else {
            DeviceHardwareKind.LAPTOP
        }
    }
    if (k == OsKind.LINUX) {
        return if (n.contains("book") || n.contains("thinkpad") || n.contains("laptop")) {
            DeviceHardwareKind.LAPTOP
        } else {
            DeviceHardwareKind.PI
        }
    }
    if (n.contains("book") || n.contains("laptop") || n.contains("xps") || n.contains("thinkpad") || n.contains("笔记本")) {
        return DeviceHardwareKind.LAPTOP
    }
    return DeviceHardwareKind.WORKSTATION
}

/**
 * Braun / Apple 工业几何风格硬件插画底板（纯 Jetpack Compose Canvas 绘制，零位图依赖）。
 */
@Composable
fun DeviceArtworkPlate(
    os: String?,
    name: String? = null,
    live: Boolean = false,
    modifier: Modifier = Modifier,
    cornerRadius: Dp = 10.dp,
    contentPadding: Dp = 6.dp,
) {
    val dark = LocalAirhandDark.current
    val kind = inferDeviceHardwareKind(os, name)
    val plateBg = Brand.plateBg(dark)
    val borderColor = MaterialTheme.colorScheme.outlineVariant
    val ink = MaterialTheme.colorScheme.onSurface
    val inkMuted = MaterialTheme.colorScheme.onSurfaceVariant
    val surface = MaterialTheme.colorScheme.surfaceContainer
    val subtle = MaterialTheme.colorScheme.surfaceContainerHigh
    val ledColor = if (live) Brand.goodText(dark) else inkMuted.copy(alpha = 0.45f)

    Box(
        modifier = modifier
            .clip(RoundedCornerShape(cornerRadius))
            .background(plateBg)
            .border(1.dp, borderColor, RoundedCornerShape(cornerRadius))
            .padding(contentPadding),
        contentAlignment = Alignment.Center,
    ) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val w = size.width
            val h = size.height
            val scale = minOf(w / 180f, h / 110f)
            val ox = (w - 180f * scale) / 2f
            val oy = (h - 110f * scale) / 2f
            fun x(v: Float) = ox + v * scale
            fun y(v: Float) = oy + v * scale
            fun s(v: Float) = v * scale
            val strokeMain = Stroke(width = maxOf(1.2f, s(1.8f)), cap = StrokeCap.Round)
            val strokeThin = Stroke(width = maxOf(0.8f, s(1.0f)), cap = StrokeCap.Round)

            when (kind) {
                DeviceHardwareKind.WORKSTATION -> {
                    // 支架底座
                    drawLine(inkMuted, Offset(x(74f), y(92f)), Offset(x(106f), y(92f)), strokeWidth = maxOf(1.6f, s(2.6f)), cap = StrokeCap.Round)
                    drawLine(inkMuted, Offset(x(90f), y(80f)), Offset(x(90f), y(92f)), strokeWidth = maxOf(1.6f, s(2.6f)), cap = StrokeCap.Round)
                    // 机身外框
                    drawRoundRect(surface, Offset(x(28f), y(14f)), Size(s(124f), s(68f)), CornerRadius(s(6f), s(6f)))
                    drawRoundRect(ink, Offset(x(28f), y(14f)), Size(s(124f), s(68f)), CornerRadius(s(6f), s(6f)), style = strokeMain)
                    // 内屏
                    drawRoundRect(subtle, Offset(x(34f), y(20f)), Size(s(112f), s(54f)), CornerRadius(s(3f), s(3f)))
                    drawRoundRect(borderColor, Offset(x(34f), y(20f)), Size(s(112f), s(54f)), CornerRadius(s(3f), s(3f)), style = strokeThin)
                    // 桌面窗口骨架
                    drawRoundRect(surface, Offset(x(40f), y(26f)), Size(s(62f), s(36f)), CornerRadius(s(2f), s(2f)))
                    drawRoundRect(borderColor, Offset(x(40f), y(26f)), Size(s(62f), s(36f)), CornerRadius(s(2f), s(2f)), style = strokeThin)
                    drawRoundRect(surface, Offset(x(107f), y(26f)), Size(s(33f), s(42f)), CornerRadius(s(2f), s(2f)))
                    drawRoundRect(borderColor, Offset(x(107f), y(26f)), Size(s(33f), s(42f)), CornerRadius(s(2f), s(2f)), style = strokeThin)
                    // LED
                    drawCircle(ledColor, radius = maxOf(1.5f, s(2.0f)), center = Offset(x(90f), y(78f)))
                }

                DeviceHardwareKind.LAPTOP -> {
                    // 屏幕
                    drawRoundRect(surface, Offset(x(38f), y(18f)), Size(s(104f), s(64f)), CornerRadius(s(6f), s(6f)))
                    drawRoundRect(ink, Offset(x(38f), y(18f)), Size(s(104f), s(64f)), CornerRadius(s(6f), s(6f)), style = strokeMain)
                    drawRoundRect(subtle, Offset(x(44f), y(24f)), Size(s(92f), s(52f)), CornerRadius(s(2.5f), s(2.5f)))
                    drawRoundRect(borderColor, Offset(x(44f), y(24f)), Size(s(92f), s(52f)), CornerRadius(s(2.5f), s(2.5f)), style = strokeThin)
                    // 底座
                    val base = Path().apply {
                        moveTo(x(22f), y(82f))
                        lineTo(x(158f), y(82f))
                        lineTo(x(152f), y(90f))
                        lineTo(x(28f), y(90f))
                        close()
                    }
                    drawPath(base, surface)
                    drawPath(base, ink, style = strokeMain)
                    drawCircle(ledColor, radius = maxOf(1.4f, s(1.8f)), center = Offset(x(142f), y(86f)))
                }

                DeviceHardwareKind.TABLET -> {
                    drawRoundRect(surface, Offset(x(36f), y(18f)), Size(s(108f), s(74f)), CornerRadius(s(9f), s(9f)))
                    drawRoundRect(ink, Offset(x(36f), y(18f)), Size(s(108f), s(74f)), CornerRadius(s(9f), s(9f)), style = strokeMain)
                    drawRoundRect(subtle, Offset(x(43f), y(25f)), Size(s(94f), s(60f)), CornerRadius(s(4f), s(4f)))
                    drawRoundRect(surface, Offset(x(47f), y(29f)), Size(s(14f), s(52f)), CornerRadius(s(2f), s(2f)))
                    drawRoundRect(surface, Offset(x(65f), y(29f)), Size(s(68f), s(52f)), CornerRadius(s(2f), s(2f)))
                    drawCircle(ledColor, radius = maxOf(1.4f, s(1.6f)), center = Offset(x(90f), y(21.5f)))
                }

                DeviceHardwareKind.PHONE -> {
                    drawRoundRect(surface, Offset(x(66f), y(12f)), Size(s(48f), s(86f)), CornerRadius(s(9f), s(9f)))
                    drawRoundRect(ink, Offset(x(66f), y(12f)), Size(s(48f), s(86f)), CornerRadius(s(9f), s(9f)), style = strokeMain)
                    drawRoundRect(subtle, Offset(x(71f), y(18f)), Size(s(38f), s(74f)), CornerRadius(s(5f), s(5f)))
                    drawRoundRect(surface, Offset(x(75f), y(28f)), Size(s(30f), s(18f)), CornerRadius(s(2.5f), s(2.5f)))
                    drawRoundRect(surface, Offset(x(75f), y(50f)), Size(s(30f), s(22f)), CornerRadius(s(2.5f), s(2.5f)))
                    drawCircle(ledColor, radius = maxOf(1.4f, s(1.8f)), center = Offset(x(90f), y(87f)))
                }

                DeviceHardwareKind.TV -> {
                    drawRoundRect(surface, Offset(x(22f), y(16f)), Size(s(136f), s(70f)), CornerRadius(s(5f), s(5f)))
                    drawRoundRect(ink, Offset(x(22f), y(16f)), Size(s(136f), s(70f)), CornerRadius(s(5f), s(5f)), style = strokeMain)
                    drawRoundRect(subtle, Offset(x(27f), y(21f)), Size(s(126f), s(60f)), CornerRadius(s(2.5f), s(2.5f)))
                    drawLine(inkMuted, Offset(x(54f), y(86f)), Offset(x(46f), y(95f)), strokeWidth = maxOf(1.5f, s(2.4f)), cap = StrokeCap.Round)
                    drawLine(inkMuted, Offset(x(126f), y(86f)), Offset(x(134f), y(95f)), strokeWidth = maxOf(1.5f, s(2.4f)), cap = StrokeCap.Round)
                    drawCircle(ledColor, radius = maxOf(1.4f, s(1.8f)), center = Offset(x(90f), y(83.5f)))
                }

                DeviceHardwareKind.PI -> {
                    drawRoundRect(surface, Offset(x(40f), y(28f)), Size(s(100f), s(54f)), CornerRadius(s(7f), s(7f)))
                    drawRoundRect(ink, Offset(x(40f), y(28f)), Size(s(100f), s(54f)), CornerRadius(s(7f), s(7f)), style = strokeMain)
                    for (ry in listOf(44f, 51f, 58f, 65f)) {
                        drawLine(borderColor, Offset(x(52f), y(ry)), Offset(x(96f), y(ry)), strokeWidth = maxOf(1.2f, s(2.0f)), cap = StrokeCap.Round)
                    }
                    drawRoundRect(subtle, Offset(x(110f), y(42f)), Size(s(18f), s(12f)), CornerRadius(s(2f), s(2f)))
                    drawRoundRect(inkMuted, Offset(x(110f), y(42f)), Size(s(18f), s(12f)), CornerRadius(s(2f), s(2f)), style = strokeThin)
                    drawCircle(ledColor, radius = maxOf(1.8f, s(2.5f)), center = Offset(x(114f), y(65f)))
                }
            }
        }
    }
}
