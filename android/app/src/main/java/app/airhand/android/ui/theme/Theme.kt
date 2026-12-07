package app.airhand.android.ui.theme

import android.app.Activity
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import app.airhand.android.data.ThemeMode

val LocalAirhandDark = staticCompositionLocalOf { false }

/**
 * Airhand Client Studio 视觉令牌：
 * - 主界面采用 Ceramic Daylight White（陶瓷日间白）与 Carbon Dark（曜石碳黑）双主题；
 * - 远控会话浮层（HUD / 软键盘 / 快捷胶囊）保留暗色磨砂玻璃层级，确保画面沉浸零干扰。
 */
object Brand {
    // 保留语义梯度与品牌色（兼容既有引用，收敛为工业钴蓝/青灰）
    val c1 = Color(0xFF111827)
    val c2 = Color(0xFF2563EB)
    val c3 = Color(0xFF0284C7)
    val accent = Color(0xFF2563EB)
    val cobalt = Color(0xFF2563EB)
    val cobaltDark = Color(0xFF3B82F6)
    val lan = Color(0xFF0284C7)
    val lanDark = Color(0xFF0EA5E9)
    val good = Color(0xFF10B981)
    val goodLight = Color(0xFF059669)
    val warn = Color(0xFFF59E0B)
    val warnLight = Color(0xFFD97706)
    val bad = Color(0xFFEF4444)
    val badLight = Color(0xFFDC2626)

    fun goodText(dark: Boolean): Color = if (dark) good else goodLight
    fun warnText(dark: Boolean): Color = if (dark) warn else warnLight
    fun badText(dark: Boolean): Color = if (dark) bad else badLight
    fun cobaltText(dark: Boolean): Color = if (dark) cobaltDark else cobalt
    fun lanText(dark: Boolean): Color = if (dark) lanDark else lan
    fun plateBg(dark: Boolean): Color = if (dark) Color(0xFF101114) else Color(0xFFF8F9FB)

    val gradient = Brush.linearGradient(listOf(Color(0xFF111827), Color(0xFF2563EB)))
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
    fun hudTextPrimary(dark: Boolean): Color = if (dark) Color.White else Color(0xFF101828)
    fun hudTextSecondary(dark: Boolean): Color = if (dark) Color(0xFFC8D1E6) else Color(0xFF475467)
    fun hudIconTint(dark: Boolean): Color = if (dark) Color(0xFFE6ECFA) else Color(0xFF101828)
    fun hudIconBg(dark: Boolean): Color = if (dark) Color.White.copy(alpha = 0.10f) else Color(0xFF101828).copy(alpha = 0.08f)
    fun sheetGlassColor(dark: Boolean): Color = if (dark) Color(0xD8131724) else Color(0xD6FFFFFF)
    fun sheetBorderColor(dark: Boolean): Color = if (dark) Color.White.copy(alpha = 0.20f) else Color(0xB3CBD5E1)
    fun keyBarBgColor(dark: Boolean): Color = if (dark) Color(0xD2111521) else Color(0xD2EEF2F9)
    fun keyBarDividerColor(dark: Boolean): Color = if (dark) Color.White.copy(alpha = 0.14f) else Color(0xFFD5DCEB)
    fun keyCapBgColor(dark: Boolean): Color = if (dark) Color(0xD8242B40) else Color(0xDCFFFFFF)
    fun keyCapBorderColor(dark: Boolean): Color = if (dark) Color(0x30FFFFFF) else Color(0xB3CBD5E1)
    fun keyCapTextColor(dark: Boolean): Color = if (dark) Color(0xFFF1F5F9) else Color(0xFF101828)
    fun noticeBgColor(dark: Boolean): Color = if (dark) Color(0xD61C1810) else Color(0xD8FFFBEB)
    fun noticeTextColor(dark: Boolean): Color = if (dark) Color.White else Color(0xFF78350F)
}

/** Carbon Dark（曜石碳黑） */
private val Dark = darkColorScheme(
    primary = Color(0xFFF3F4F6),
    onPrimary = Color(0xFF0B0C0E),
    primaryContainer = Color(0xFF1C2333),
    onPrimaryContainer = Color(0xFF93C5FD),
    secondary = Color(0xFF0EA5E9),
    onSecondary = Color(0xFF082F49),
    secondaryContainer = Color(0xFF112A3A),
    onSecondaryContainer = Color(0xFFBAE6FD),
    background = Color(0xFF0B0C0E),
    onBackground = Color(0xFFF3F4F6),
    surface = Color(0xFF0B0C0E),
    onSurface = Color(0xFFF3F4F6),
    surfaceVariant = Color(0xFF1C1E22),
    onSurfaceVariant = Color(0xFFA1A7B3),
    surfaceContainerLowest = Color(0xFF08090B),
    surfaceContainerLow = Color(0xFF111215),
    surfaceContainer = Color(0xFF141518),
    surfaceContainerHigh = Color(0xFF1C1E22),
    surfaceContainerHighest = Color(0xFF24262C),
    outline = Color(0xFF363942),
    outlineVariant = Color(0xFF27292E),
    error = Color(0xFFEF4444),
    onError = Color.White,
    errorContainer = Color(0xFF3F161A),
    onErrorContainer = Color(0xFFFECACA),
)

/** Ceramic Daylight White（陶瓷日间白） */
private val Light = lightColorScheme(
    primary = Color(0xFF111827),
    onPrimary = Color.White,
    primaryContainer = Color(0xFFEFF6FF),
    onPrimaryContainer = Color(0xFF1D4ED8),
    secondary = Color(0xFF0284C7),
    onSecondary = Color.White,
    secondaryContainer = Color(0xFFF0F9FF),
    onSecondaryContainer = Color(0xFF075985),
    background = Color(0xFFF5F6F8),
    onBackground = Color(0xFF101828),
    surface = Color(0xFFF5F6F8),
    onSurface = Color(0xFF101828),
    surfaceVariant = Color(0xFFF2F4F7),
    onSurfaceVariant = Color(0xFF475467),
    surfaceContainerLowest = Color.White,
    surfaceContainerLow = Color(0xFFFAFAFB),
    surfaceContainer = Color.White,
    surfaceContainerHigh = Color(0xFFF2F4F7),
    surfaceContainerHighest = Color(0xFFEAECF0),
    outline = Color(0xFFD0D5DD),
    outlineVariant = Color(0xFFE4E7EC),
    error = Color(0xFFDC2626),
    onError = Color.White,
    errorContainer = Color(0xFFFEF2F2),
    onErrorContainer = Color(0xFF991B1B),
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
            typography = base.copy(
                headlineMedium = base.headlineMedium.copy(fontWeight = FontWeight.SemiBold, letterSpacing = (-0.4).sp),
                titleLarge = base.titleLarge.copy(fontWeight = FontWeight.SemiBold, letterSpacing = (-0.3).sp),
                titleMedium = base.titleMedium.copy(fontWeight = FontWeight.SemiBold, letterSpacing = (-0.15).sp),
                titleSmall = base.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                labelLarge = base.labelLarge.copy(fontWeight = FontWeight.SemiBold),
            ),
            content = content,
        )
    }
}

/** 大号的控制码数字 */
val CodeStyle = TextStyle(fontFamily = Mono, fontWeight = FontWeight.SemiBold, fontSize = 40.sp, letterSpacing = 2.sp)
