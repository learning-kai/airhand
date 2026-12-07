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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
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
 * Apple / Braun 工业级硬件插画底板（1:1 复刻 Airhand Client Studio 原型 220x120 比例，纯 Compose Canvas 绘制）。
 */
@Composable
fun DeviceArtworkPlate(
    os: String?,
    name: String? = null,
    live: Boolean = true,
    modifier: Modifier = Modifier,
    cornerRadius: Dp = 8.dp,
    contentPadding: Dp = 6.dp,
) {
    val dark = LocalAirhandDark.current
    val kind = inferDeviceHardwareKind(os, name)
    val plateBg = Brand.plateBg(dark)
    val borderColor = MaterialTheme.colorScheme.outlineVariant
    val alum = if (dark) Color(0xFF252830) else Color(0xFFF3F4F6)
    val alum2 = if (dark) Color(0xFF1B1D24) else Color(0xFFE5E7EB)
    val strokeCol = if (dark) Color(0xFF3A3E4A) else Color(0xFFD0D5DD)
    val shadowCol = if (dark) Color(0x73000000) else Color(0x14101828)
    val bezel = Color(0xFF111827)
    val scr = if (live) Color(0xFF1E293B) else Color(0xFF18181B)
    val panelDark = Color(0xFF0F172A)
    val led = if (live) Brand.goodText(dark) else Color(0xFF98A2B3)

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
            val scale = minOf(w / 220f, h / 120f)
            val ox = (w - 220f * scale) / 2f
            val oy = (h - 120f * scale) / 2f
            fun x(v: Float) = ox + v * scale
            fun y(v: Float) = oy + v * scale
            fun s(v: Float) = v * scale
            val st12 = Stroke(width = maxOf(0.9f, s(1.2f)), cap = StrokeCap.Round, join = StrokeJoin.Round)
            val st10 = Stroke(width = maxOf(0.8f, s(1.0f)), cap = StrokeCap.Round, join = StrokeJoin.Round)
            val stWave = Stroke(width = maxOf(1.1f, s(1.5f)), cap = StrokeCap.Round, join = StrokeJoin.Round)

            when (kind) {
                DeviceHardwareKind.WORKSTATION -> {
                    drawOval(shadowCol, Offset(x(24f), y(104f)), Size(s(168f), s(10f)))
                    // 5K Pro Display
                    drawRoundRect(alum, Offset(x(14f), y(14f)), Size(s(134f), s(72f)), CornerRadius(s(4f)))
                    drawRoundRect(strokeCol, Offset(x(14f), y(14f)), Size(s(134f), s(72f)), CornerRadius(s(4f)), style = st12)
                    drawRoundRect(bezel, Offset(x(18f), y(18f)), Size(s(126f), s(64f)), CornerRadius(s(2f)))
                    drawRoundRect(scr, Offset(x(21f), y(21f)), Size(s(120f), s(58f)), CornerRadius(s(1.5f)))
                    if (live) {
                        drawRoundRect(panelDark, Offset(x(25f), y(25f)), Size(s(32f), s(50f)), CornerRadius(s(1.5f)))
                        drawLine(Color(0xFF64748B), Offset(x(29f), y(31f)), Offset(x(50f), y(31f)), maxOf(1f, s(1.5f)))
                        drawLine(Color(0xFF475569), Offset(x(29f), y(37f)), Offset(x(46f), y(37f)), maxOf(1f, s(1.5f)))
                        drawRoundRect(panelDark, Offset(x(61f), y(25f)), Size(s(76f), s(30f)), CornerRadius(s(1.5f)))
                        val wave = Path().apply {
                            moveTo(x(65f), y(48f))
                            lineTo(x(78f), y(40f))
                            lineTo(x(90f), y(44f))
                            lineTo(x(104f), y(32f))
                            lineTo(x(118f), y(38f))
                            lineTo(x(132f), y(30f))
                        }
                        drawPath(wave, led, style = stWave)
                        drawRoundRect(panelDark, Offset(x(61f), y(59f)), Size(s(76f), s(16f)), CornerRadius(s(1.5f)))
                        drawLine(Color(0xFF94A3B8), Offset(x(65f), y(67f)), Offset(x(110f), y(67f)), maxOf(0.9f, s(1.3f)))
                    }
                    // Precision Aluminum Stand
                    drawRect(alum2, Offset(x(74f), y(86f)), Size(s(14f), s(14f)))
                    drawRect(alum2, Offset(x(60f), y(100f)), Size(s(42f), s(4f)))
                    drawRect(strokeCol, Offset(x(60f), y(100f)), Size(s(42f), s(4f)), style = st10)
                    // Compact SFF Brushed Aluminum Tower
                    drawRoundRect(alum, Offset(x(160f), y(28f)), Size(s(44f), s(76f)), CornerRadius(s(4f)))
                    drawRoundRect(strokeCol, Offset(x(160f), y(28f)), Size(s(44f), s(76f)), CornerRadius(s(4f)), style = st12)
                    drawRoundRect(alum2, Offset(x(166f), y(34f)), Size(s(32f), s(44f)), CornerRadius(s(2f)))
                    for (ry in listOf(41f, 47f, 53f, 59f, 65f, 71f)) {
                        drawLine(strokeCol, Offset(x(171f), y(ry)), Offset(x(193f), y(ry)), maxOf(0.9f, s(1.2f)))
                    }
                    drawRoundRect(strokeCol, Offset(x(167f), y(86f)), Size(s(9f), s(3f)), CornerRadius(s(1f)))
                    drawCircle(led, radius = maxOf(1.6f, s(2.6f)), center = Offset(x(193f), y(87.5f)))
                }

                DeviceHardwareKind.LAPTOP -> {
                    drawOval(shadowCol, Offset(x(32f), y(104.5f)), Size(s(156f), s(9f)))
                    drawRoundRect(alum, Offset(x(38f), y(16f)), Size(s(144f), s(82f)), CornerRadius(s(6f)))
                    drawRoundRect(strokeCol, Offset(x(38f), y(16f)), Size(s(144f), s(82f)), CornerRadius(s(6f)), style = st12)
                    drawRoundRect(bezel, Offset(x(42f), y(20f)), Size(s(136f), s(74f)), CornerRadius(s(3f)))
                    drawRoundRect(scr, Offset(x(45f), y(23f)), Size(s(130f), s(68f)), CornerRadius(s(1.5f)))
                    drawCircle(Color(0xFF64748B), radius = maxOf(0.9f, s(1.2f)), center = Offset(x(110f), y(21.5f)))
                    if (live) {
                        drawRoundRect(panelDark, Offset(x(52f), y(30f)), Size(s(116f), s(54f)), CornerRadius(s(2f)))
                        drawLine(Color(0xFFCBD5E1), Offset(x(59f), y(39f)), Offset(x(112f), y(39f)), maxOf(1f, s(1.5f)))
                        drawLine(Color(0xFF475569), Offset(x(59f), y(47f)), Offset(x(148f), y(47f)), maxOf(0.9f, s(1.3f)))
                        drawLine(Color(0xFF475569), Offset(x(59f), y(54f)), Offset(x(134f), y(54f)), maxOf(0.9f, s(1.3f)))
                        drawLine(led, Offset(x(59f), y(65f)), Offset(x(108f), y(65f)), maxOf(1.1f, s(1.6f)))
                    }
                    val deck = Path().apply {
                        moveTo(x(22f), y(98f))
                        lineTo(x(198f), y(98f))
                        lineTo(x(191f), y(107f))
                        lineTo(x(29f), y(107f))
                        close()
                    }
                    drawPath(deck, alum2)
                    drawPath(deck, strokeCol, style = st12)
                    drawRect(strokeCol, Offset(x(97f), y(98f)), Size(s(26f), s(3f)))
                    drawCircle(led, radius = maxOf(1.3f, s(2.0f)), center = Offset(x(186f), y(102f)))
                }

                DeviceHardwareKind.TABLET -> {
                    drawOval(shadowCol, Offset(x(38f), y(106f)), Size(s(144f), s(8f)))
                    // Magnetic Stylus
                    drawRoundRect(alum, Offset(x(64f), y(9f)), Size(s(92f), s(5.5f)), CornerRadius(s(2.75f)))
                    drawRoundRect(strokeCol, Offset(x(64f), y(9f)), Size(s(92f), s(5.5f)), CornerRadius(s(2.75f)), style = st10)
                    // Tablet body
                    drawRoundRect(alum, Offset(x(34f), y(18f)), Size(s(152f), s(88f)), CornerRadius(s(9f)))
                    drawRoundRect(strokeCol, Offset(x(34f), y(18f)), Size(s(152f), s(88f)), CornerRadius(s(9f)), style = st12)
                    drawRoundRect(bezel, Offset(x(39f), y(23f)), Size(s(142f), s(78f)), CornerRadius(s(5f)))
                    drawRoundRect(scr, Offset(x(42f), y(26f)), Size(s(136f), s(72f)), CornerRadius(s(3f)))
                    if (live) {
                        drawRoundRect(Color(0xFFF8FAFC), Offset(x(46f), y(30f)), Size(s(80f), s(64f)), CornerRadius(s(2f)))
                        drawLine(Color(0xFF334155), Offset(x(52f), y(39f)), Offset(x(96f), y(39f)), maxOf(1f, s(1.6f)))
                        drawLine(Color(0xFF94A3B8), Offset(x(52f), y(47f)), Offset(x(116f), y(47f)), maxOf(0.9f, s(1.3f)))
                        drawLine(Color(0xFF94A3B8), Offset(x(52f), y(54f)), Offset(x(108f), y(54f)), maxOf(0.9f, s(1.3f)))
                        drawRoundRect(panelDark, Offset(x(120f), y(58f)), Size(s(54f), s(32f)), CornerRadius(s(2.5f)))
                        drawRoundRect(led, Offset(x(120f), y(58f)), Size(s(54f), s(32f)), CornerRadius(s(2.5f)), style = st10)
                    }
                    drawCircle(led, radius = maxOf(1.4f, s(2.2f)), center = Offset(x(171f), y(31f)))
                }

                DeviceHardwareKind.PHONE -> {
                    drawOval(shadowCol, Offset(x(78f), y(108.5f)), Size(s(64f), s(7f)))
                    drawRoundRect(alum, Offset(x(82f), y(10f)), Size(s(56f), s(98f)), CornerRadius(s(11f)))
                    drawRoundRect(strokeCol, Offset(x(82f), y(10f)), Size(s(56f), s(98f)), CornerRadius(s(11f)), style = st12)
                    drawRoundRect(bezel, Offset(x(86f), y(14f)), Size(s(48f), s(90f)), CornerRadius(s(7.5f)))
                    drawRoundRect(scr, Offset(x(88f), y(16f)), Size(s(44f), s(86f)), CornerRadius(s(6f)))
                    drawCircle(Color(0xFF475569), radius = maxOf(1f, s(1.5f)), center = Offset(x(110f), y(20f)))
                    if (live) {
                        drawRoundRect(panelDark, Offset(x(92f), y(27f)), Size(s(36f), s(22f)), CornerRadius(s(2.5f)))
                        val dash = Stroke(
                            width = maxOf(0.8f, s(1.0f)),
                            pathEffect = PathEffect.dashPathEffect(floatArrayOf(s(3f), s(3f))),
                        )
                        drawRoundRect(Color(0x26FFFFFF), Offset(x(92f), y(54f)), Size(s(36f), s(42f)), CornerRadius(s(2.5f)), style = dash)
                        drawCircle(led, radius = maxOf(1.6f, s(2.6f)), center = Offset(x(110f), y(75f)))
                    }
                }

                DeviceHardwareKind.PI -> {
                    drawOval(shadowCol, Offset(x(42f), y(101f)), Size(s(136f), s(8f)))
                    // Gold 40-Pin GPIO Strip
                    drawRoundRect(Color(0xFF1E293B), Offset(x(54f), y(18f)), Size(s(84f), s(8f)), CornerRadius(s(1.5f)))
                    for (i in 0 until 12) {
                        drawCircle(Color(0xFFF59E0B), radius = maxOf(1f, s(1.4f)), center = Offset(x(59f + i * 6.7f), y(22f)))
                    }
                    drawRoundRect(alum, Offset(x(44f), y(26f)), Size(s(132f), s(72f)), CornerRadius(s(5f)))
                    drawRoundRect(strokeCol, Offset(x(44f), y(26f)), Size(s(132f), s(72f)), CornerRadius(s(5f)), style = st12)
                    for (ry in listOf(36f, 44f, 52f, 60f, 68f, 76f, 84f)) {
                        drawLine(strokeCol, Offset(x(52f), y(ry)), Offset(x(144f), y(ry)), maxOf(1f, s(1.6f)))
                    }
                    drawRoundRect(alum2, Offset(x(150f), y(34f)), Size(s(20f), s(24f)), CornerRadius(s(2f)))
                    drawRoundRect(bezel, Offset(x(154f), y(40f)), Size(s(12f), s(12f)), CornerRadius(s(1f)))
                    drawCircle(led, radius = maxOf(1.6f, s(2.6f)), center = Offset(x(156f), y(86f)))
                    drawCircle(Color(0xFFF59E0B).copy(alpha = if (live) 0.9f else 0.25f), radius = maxOf(1.6f, s(2.6f)), center = Offset(x(165f), y(86f)))
                }

                DeviceHardwareKind.TV -> {
                    drawOval(shadowCol, Offset(x(34f), y(107f)), Size(s(152f), s(8f)))
                    drawRoundRect(bezel, Offset(x(20f), y(16f)), Size(s(180f), s(80f)), CornerRadius(s(4f)))
                    drawRoundRect(strokeCol, Offset(x(20f), y(16f)), Size(s(180f), s(80f)), CornerRadius(s(4f)), style = st12)
                    drawRoundRect(scr, Offset(x(24f), y(20f)), Size(s(172f), s(72f)), CornerRadius(s(2f)))
                    if (live) {
                        val wave = Path().apply {
                            moveTo(x(38f), y(68f))
                            lineTo(x(62f), y(56f))
                            lineTo(x(84f), y(62f))
                            lineTo(x(110f), y(44f))
                            lineTo(x(136f), y(54f))
                            lineTo(x(162f), y(40f))
                            lineTo(x(184f), y(48f))
                        }
                        drawPath(wave, led, style = stWave)
                    }
                    drawLine(strokeCol, Offset(x(58f), y(96f)), Offset(x(48f), y(108f)), maxOf(1.6f, s(2.4f)), cap = StrokeCap.Round)
                    drawLine(strokeCol, Offset(x(162f), y(96f)), Offset(x(172f), y(108f)), maxOf(1.6f, s(2.4f)), cap = StrokeCap.Round)
                    drawCircle(led, radius = maxOf(1.3f, s(2.0f)), center = Offset(x(110f), y(94f)))
                }
            }
        }
    }
}
