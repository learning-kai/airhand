package app.airhand.android.ui.theme

import android.app.Activity
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import app.airhand.android.data.ThemeMode

val LocalAirhandDark = staticCompositionLocalOf { true }

/** 品牌色与柔和磨砂浮层令牌：深色暮蓝灰与浅色云雾白双主题自适应 */
object Brand {
    val c1 = Color(0xFF5B89F4)
    val c2 = Color(0xFF4B77E5)
    val c3 = Color(0xFF4EB6D8)
    val accent = Color(0xFF86B1FF)
    val good = Color(0xFF4CD3A5)
    val goodLight = Color(0xFF129B73)
    val warn = Color(0xFFF5C16C)
    val warnLight = Color(0xFFC47714)
    val bad = Color(0xFFF27C8D)
    val badLight = Color(0xFFD44D63)
    fun goodText(dark: Boolean): Color = if (dark) good else goodLight
    fun warnText(dark: Boolean): Color = if (dark) warn else warnLight
    fun badText(dark: Boolean): Color = if (dark) bad else badLight
    val gradient = Brush.linearGradient(listOf(c1, c2, c3))
    val pillGradient = Brush.linearGradient(listOf(Color(0xE8171C2B), Color(0xE80E121D)))
    val hudSurface = Color(0xCC0D111C)
    val hudBorder = Color(0x36FFFFFF)
    val sheetGlass = Color(0xF5121623)
    val keyBarBg = Color(0xEB111521)
    val keyCapBg = Color(0xFF23293D)
    val keyCapBorder = Color(0x28FFFFFF)

    fun pillBrush(dark: Boolean): Brush = if (dark) {
        Brush.linearGradient(listOf(Color(0xC8171C2B), Color(0xC80E121D)))
    } else {
        Brush.linearGradient(listOf(Color(0xCCFFFFFF), Color(0xC4EEF2FA)))
    }
    fun pillBorder(dark: Boolean): Color = if (dark) Color.White.copy(alpha = 0.24f) else Color(0x99CBD5E1)
    fun hudBg(dark: Boolean): Color = if (dark) Color(0xBF0D111C) else Color(0xC4FFFFFF)
    fun hudBorderColor(dark: Boolean): Color = if (dark) Color(0x3DFFFFFF) else Color(0x99CBD5E1)
    fun hudTextPrimary(dark: Boolean): Color = if (dark) Color.White else Color(0xFF0F172A)
    fun hudTextSecondary(dark: Boolean): Color = if (dark) Color(0xFFC8D1E6) else Color(0xFF334155)
    fun hudIconTint(dark: Boolean): Color = if (dark) Color(0xFFE6ECFA) else Color(0xFF0F172A)
    fun hudIconBg(dark: Boolean): Color = if (dark) Color.White.copy(alpha = 0.10f) else Color(0xFF0F172A).copy(alpha = 0.08f)
    /** 设备硬件插画底板：对应桌面端 --plate-bg（深色 #101114 / 浅色 #f8f9fb） */
    fun plateBg(dark: Boolean): Color = if (dark) Color(0xFF101114) else Color(0xFFF8F9FB)
    fun sheetGlassColor(dark: Boolean): Color = if (dark) Color(0xD8131724) else Color(0xD6FFFFFF)
    fun sheetBorderColor(dark: Boolean): Color = if (dark) Color.White.copy(alpha = 0.20f) else Color(0xB3CBD5E1)
    fun keyBarBgColor(dark: Boolean): Color = if (dark) Color(0xD2111521) else Color(0xD2EEF2F9)
    fun keyBarDividerColor(dark: Boolean): Color = if (dark) Color.White.copy(alpha = 0.14f) else Color(0xFFD5DCEB)
    fun keyCapBgColor(dark: Boolean): Color = if (dark) Color(0xD8242B40) else Color(0xDCFFFFFF)
    fun keyCapBorderColor(dark: Boolean): Color = if (dark) Color(0x30FFFFFF) else Color(0xB3CBD5E1)
    fun keyCapTextColor(dark: Boolean): Color = if (dark) Color(0xFFF1F5F9) else Color(0xFF0F172A)
    fun noticeBgColor(dark: Boolean): Color = if (dark) Color(0xD61C1810) else Color(0xD8FFFBEB)
    fun noticeTextColor(dark: Boolean): Color = if (dark) Color.White else Color(0xFF78350F)
}

private val Dark = darkColorScheme(
    primary = Brand.accent,
    onPrimary = Color(0xFF0B254A),
    primaryContainer = Color(0xFF213658),
    onPrimaryContainer = Color(0xFFE1ECFF),
    secondary = Brand.c3,
    onSecondary = Color(0xFF06343C),
    secondaryContainer = Color(0xFF1D3844),
    onSecondaryContainer = Color(0xFFC6EFF7),
    background = Color(0xFF121722),
    onBackground = Color(0xFFEEF2FA),
    surface = Color(0xFF121722),
    onSurface = Color(0xFFEEF2FA),
    surfaceVariant = Color(0xFF1D2433),
    onSurfaceVariant = Color(0xFFAEB8CC),
    surfaceContainerLowest = Color(0xFF0D111A),
    surfaceContainerLow = Color(0xFF151B28),
    surfaceContainer = Color(0xFF1A2130),
    surfaceContainerHigh = Color(0xFF222B3E),
    surfaceContainerHighest = Color(0xFF2A354C),
    outline = Color(0xFF424D66),
    outlineVariant = Color(0xFF283145),
    error = Brand.bad,
    onError = Color.White,
    errorContainer = Color(0xFF47202A),
    onErrorContainer = Color(0xFFFFDDE2),
)

private val Light = lightColorScheme(
    primary = Color(0xFF4774E6),
    onPrimary = Color.White,
    primaryContainer = Color(0xFFE6EEFF),
    onPrimaryContainer = Color(0xFF1B3A7A),
    secondary = Color(0xFF2B91A8),
    secondaryContainer = Color(0xFFDEF4F8),
    onSecondaryContainer = Color(0xFF0D3C47),
    background = Color(0xFFF5F7FB),
    onBackground = Color(0xFF1E293B),
    surface = Color(0xFFF5F7FB),
    onSurface = Color(0xFF1E293B),
    surfaceVariant = Color(0xFFEAEFF7),
    onSurfaceVariant = Color(0xFF526077),
    surfaceContainerLowest = Color.White,
    surfaceContainerLow = Color(0xFFF9FAFD),
    surfaceContainer = Color.White,
    surfaceContainerHigh = Color(0xFFEEF2F9),
    surfaceContainerHighest = Color(0xFFE6ECF7),
    outline = Color(0xFF7B879E),
    outlineVariant = Color(0xFFDCE3F0),
    error = Color(0xFFD44D63),
)

private val SoftShapes = Shapes(
    extraSmall = RoundedCornerShape(10.dp),
    small = RoundedCornerShape(14.dp),
    medium = RoundedCornerShape(20.dp),
    large = RoundedCornerShape(24.dp),
    extraLarge = RoundedCornerShape(28.dp),
)

val Mono = FontFamily.Monospace

@Composable
fun resolveDarkTheme(mode: ThemeMode): Boolean = when (mode) {
    ThemeMode.AUTO -> isSystemInDarkTheme()
    ThemeMode.LIGHT -> false
    ThemeMode.DARK -> true
}

@Composable
fun AirhandTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val view = LocalView.current
    if (!view.isInEditMode) {
        SideEffect {
            val win = (view.context as? Activity)?.window
            if (win != null) {
                val ctrl = WindowCompat.getInsetsController(win, view)
                ctrl.isAppearanceLightStatusBars = !dark
                ctrl.isAppearanceLightNavigationBars = !dark
            }
        }
    }
    val base = Typography()
    CompositionLocalProvider(LocalAirhandDark provides dark) {
        MaterialTheme(
            colorScheme = if (dark) Dark else Light,
            shapes = SoftShapes,
            typography = base.copy(
                headlineMedium = base.headlineMedium.copy(fontWeight = FontWeight.SemiBold, letterSpacing = (-0.3).sp),
                titleLarge = base.titleLarge.copy(fontWeight = FontWeight.SemiBold, letterSpacing = (-0.2).sp),
                titleMedium = base.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                titleSmall = base.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                labelLarge = base.labelLarge.copy(fontWeight = FontWeight.SemiBold),
            ),
            content = content,
        )
    }
}

/** 大号的控制码数字 */
val CodeStyle = TextStyle(fontFamily = Mono, fontWeight = FontWeight.SemiBold, fontSize = 40.sp, letterSpacing = 2.sp)
