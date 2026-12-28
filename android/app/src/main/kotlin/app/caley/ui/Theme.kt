package app.caley.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import app.caley.Look
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.pow
import kotlin.math.sin

// Caley's look (frontend/src/styles/app.scss): greys leaning toward its violet
private val light = lightColorScheme(
    primary = Color(0xFF4B3FBF), onPrimary = Color.White, primaryContainer = Color(0xFFE2DEFB), onPrimaryContainer = Color(0xFF2B2280),
    secondary = Color(0xFF4B3FBF), onSecondary = Color.White, secondaryContainer = Color(0xFFE2DEFB), onSecondaryContainer = Color(0xFF2B2280),
    tertiary = Color(0xFF1F6F45), onTertiary = Color.White, tertiaryContainer = Color(0xFFDCEFE1), onTertiaryContainer = Color(0xFF14452A),
    background = Color(0xFFF7F6FB), onBackground = Color(0xFF1D1B29), surface = Color(0xFFF7F6FB), onSurface = Color(0xFF1D1B29),
    surfaceVariant = Color(0xFFE9E7F3), onSurfaceVariant = Color(0xFF5E5A70), surfaceTint = Color(0xFF4B3FBF),
    surfaceContainerLowest = Color(0xFFFDFDFF), surfaceContainerLow = Color(0xFFFDFDFF), surfaceContainer = Color(0xFFECEAF6),
    surfaceContainerHigh = Color(0xFFFDFDFF), surfaceContainerHighest = Color(0xFFE9E7F3),
    outline = Color(0xFF8A859C), outlineVariant = Color(0xFFDCD9E8), error = Color(0xFFB3261E), onError = Color.White,
    errorContainer = Color(0xFFFBE0DD), onErrorContainer = Color(0xFF6B1510), inverseSurface = Color(0xFF2B2838), inverseOnSurface = Color(0xFFF4F2FF), inversePrimary = Color(0xFFC3BBFF),
)
private val dark = darkColorScheme(
    primary = Color(0xFFBEB6FF), onPrimary = Color(0xFF231A66), primaryContainer = Color(0xFF38325F), onPrimaryContainer = Color(0xFFE4DFFF),
    secondary = Color(0xFFBEB6FF), onSecondary = Color(0xFF231A66), secondaryContainer = Color(0xFF38325F), onSecondaryContainer = Color(0xFFE4DFFF),
    tertiary = Color(0xFF8FD6AA), onTertiary = Color(0xFF0B3A20), tertiaryContainer = Color(0xFF1F4A31), onTertiaryContainer = Color(0xFFD5F0DE),
    background = Color(0xFF15141D), onBackground = Color(0xFFEBE9F5), surface = Color(0xFF15141D), onSurface = Color(0xFFEBE9F5),
    surfaceVariant = Color(0xFF2B2938), onSurfaceVariant = Color(0xFFACA8BD), surfaceTint = Color(0xFFBEB6FF),
    surfaceContainerLowest = Color(0xFF201F2B), surfaceContainerLow = Color(0xFF201F2B), surfaceContainer = Color(0xFF1E1D29),
    surfaceContainerHigh = Color(0xFF2B2938), surfaceContainerHighest = Color(0xFF2B2938),
    outline = Color(0xFF7D7890), outlineVariant = Color(0xFF34313F), error = Color(0xFFFFB0A6), onError = Color(0xFF5C0F09),
    errorContainer = Color(0xFF5B211C), onErrorContainer = Color(0xFFFFDAD5), inverseSurface = Color(0xFF3A3749), inverseOnSurface = Color(0xFFF4F2FF), inversePrimary = Color(0xFFC3BBFF),
)

private val type = Typography().let {
    it.copy(
        headlineMedium = TextStyle(fontSize = 26.sp, lineHeight = 32.sp, fontWeight = FontWeight.Bold, letterSpacing = (-0.01).em),
        headlineSmall = TextStyle(fontSize = 24.sp, lineHeight = 29.sp, fontWeight = FontWeight.Bold, letterSpacing = (-0.01).em),
        titleLarge = TextStyle(fontSize = 22.sp, lineHeight = 27.sp, fontWeight = FontWeight.Bold, letterSpacing = (-0.01).em),
        titleMedium = TextStyle(fontSize = 16.sp, lineHeight = 21.sp, fontWeight = FontWeight.SemiBold),
        titleSmall = TextStyle(fontSize = 15.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold),
        bodyLarge = TextStyle(fontSize = 16.sp, lineHeight = 24.sp),
        bodyMedium = TextStyle(fontSize = 14.sp, lineHeight = 19.sp),
        bodySmall = TextStyle(fontSize = 13.sp, lineHeight = 17.sp),
        labelLarge = TextStyle(fontSize = 15.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold),
        labelMedium = TextStyle(fontSize = 12.sp, lineHeight = 16.sp, fontWeight = FontWeight.SemiBold),
    )
}

val LocalDark = staticCompositionLocalOf { false }

@Composable fun CaleyTheme(look: Look = Look.PHONE, content: @Composable () -> Unit) {
    val isDark = when (look) { Look.PHONE -> isSystemInDarkTheme(); Look.LIGHT -> false; Look.DARK -> true }
    CompositionLocalProvider(LocalDark provides isDark) {
        MaterialTheme(colorScheme = if (isDark) dark else light, typography = type, content = content)
    }
}

/** What a swipe does: behind the row, with white on it in both themes. */
object Swipe {
    val done = Color(0xFF1F6F45)
    val delete = Color(0xFFA3281F)
    val other = Color(0xFF4B3FBF)
}

/** The circle of a person: one of twelve hues round the wheel, as on the web (`data-hue`). */
val hues: List<Color> = List(12) { oklch(0.48, 0.115, it * 30.0 + 15) }

private fun oklch(l: Double, c: Double, h: Double): Color {
    val a = c * cos(h * PI / 180)
    val b = c * sin(h * PI / 180)
    val x = (l + 0.3963377774 * a + 0.2158037573 * b).pow(3)
    val y = (l - 0.1055613458 * a - 0.0638541728 * b).pow(3)
    val z = (l - 0.0894841775 * a - 1.2914855480 * b).pow(3)
    fun channel(v: Double) = (if (v <= 0.0031308) 12.92 * v else 1.055 * v.pow(1 / 2.4) - 0.055).coerceIn(0.0, 1.0).toFloat()
    return Color(
        channel(4.0767416621 * x - 3.3077115913 * y + 0.2309699292 * z),
        channel(-1.2684380046 * x + 2.6097574011 * y - 0.3413193965 * z),
        channel(-0.0041960863 * x - 0.7034186147 * y + 1.7076147010 * z),
    )
}

/** A calendar's colour as the server gives it (`#rrggbb`, perhaps with alpha). */
@Composable fun calendarColor(css: String?): Color =
    css?.removePrefix("#")?.takeIf { it.length == 6 || it.length == 8 }?.take(6)?.toLongOrNull(16)?.let { Color(0xFF000000 or it) } ?: MaterialTheme.colorScheme.primary

/** The ground of something in a calendar's colour, on which the ordinary text reads. */
@Composable fun Color.asGround(): Color = copy(alpha = if (LocalDark.current) 0.34f else 0.2f).compositeOver(MaterialTheme.colorScheme.background)
