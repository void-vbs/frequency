package io.github.frequencymic.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.ExperimentalTextApi
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.frequencymic.R

/** The brand roles that Material has no name for. Values come from design/tokens.json. */
@Immutable
data class Palette(
    val dark: Boolean,
    val bg: Color, val surface: Color, val surfaceRaised: Color, val surfaceSunken: Color,
    val line: Color, val lineStrong: Color, val text: Color, val textMuted: Color,
    val accentInk: Color, val muted: Color, val mutedText: Color,
    val ok: Color, val warn: Color, val danger: Color, val dangerText: Color,
    val waveIdle: Color,
) {
    val accent = Color(0xFFFFB61A)
    val accentText = Color(0xFF0E231D)
    val live = accent
    val liveText = accentText
    val wave1 = Color(0xFF0E231D)
    val wave2 = Color(0xFF7A4C00)
    val wave3 = Color(0xFFC27C00)
    val waveMuted = Color(0xFF8FA89E)
    val waveClip = Color(0xFFA81410)
}

private val Light = Palette(
    dark = false,
    bg = Color(0xFFE8EEEB), surface = Color(0xFFF6F9F7), surfaceRaised = Color.White, surfaceSunken = Color(0xFFDAE3DF),
    line = Color(0xFFC6D2CC), lineStrong = Color(0xFF6E7F78), text = Color(0xFF0E231D), textMuted = Color(0xFF475A53),
    accentInk = Color(0xFF7A4C00), muted = Color(0xFF24433A), mutedText = Color(0xFFEAF2EE),
    ok = Color(0xFF146A49), warn = Color(0xFF944300), danger = Color(0xFFB0221C), dangerText = Color.White,
    waveIdle = Color(0xFF6E7F78),
)

private val Dark = Palette(
    dark = true,
    bg = Color(0xFF0F1F1B), surface = Color(0xFF162A25), surfaceRaised = Color(0xFF1E352F), surfaceSunken = Color(0xFF0A1714),
    line = Color(0xFF2C463F), lineStrong = Color(0xFF718C83), text = Color(0xFFEAF2EE), textMuted = Color(0xFFA6BAB2),
    accentInk = Color(0xFFFFC64D), muted = Color(0xFF2C463F), mutedText = Color(0xFFEAF2EE),
    ok = Color(0xFF7AD9AC), warn = Color(0xFFFFA465), danger = Color(0xFFFF8F80), dangerText = Color(0xFF0E231D),
    waveIdle = Color(0xFF718C83),
)

private val LocalPalette = staticCompositionLocalOf { Light }

/** Short for the brand palette inside a composable. */
val palette: Palette
    @Composable get() = LocalPalette.current

@OptIn(ExperimentalTextApi::class)
private fun archivo(weight: Int, width: Float) = FontFamily(
    Font(
        R.font.archivo_variable,
        weight = FontWeight(weight),
        variationSettings = FontVariation.Settings(FontVariation.weight(weight), FontVariation.width(width)),
    ),
)

private val Display = archivo(700, 118f)
private val Regular = archivo(420, 100f)
private val Medium = archivo(560, 100f)
private val Scale = archivo(560, 75f)

private fun style(family: FontFamily, weight: Int, size: Int, line: Int) =
    TextStyle(fontFamily = family, fontWeight = FontWeight(weight), fontSize = size.sp, lineHeight = line.sp)

/** Numbers and version: narrow and with figures of the same width. */
val ScaleText = style(Scale, 560, 14, 20).copy(fontFeatureSettings = "tnum")

private val BrandType = Typography(
    displaySmall = style(Display, 700, 32, 38),
    headlineMedium = style(Display, 700, 28, 34),
    headlineSmall = style(Display, 700, 24, 30),
    titleLarge = style(Display, 700, 20, 26),
    titleMedium = style(Medium, 560, 17, 24),
    titleSmall = style(Medium, 560, 15, 22),
    bodyLarge = style(Regular, 420, 17, 25),
    bodyMedium = style(Regular, 420, 15, 22),
    bodySmall = style(Regular, 420, 14, 20),
    labelLarge = style(Medium, 560, 16, 22),
    labelMedium = style(Medium, 560, 14, 20),
    labelSmall = style(Medium, 560, 12, 16),
)

private val BrandShapes = Shapes(
    extraSmall = RoundedCornerShape(4.dp),
    small = RoundedCornerShape(8.dp),
    medium = RoundedCornerShape(12.dp),
    large = RoundedCornerShape(20.dp),
    extraLarge = RoundedCornerShape(28.dp),
)

private fun Palette.scheme() = (if (dark) darkColorScheme() else lightColorScheme()).copy(
    primary = accent, onPrimary = accentText, primaryContainer = accent, onPrimaryContainer = accentText,
    secondary = accentInk, onSecondary = if (dark) accentText else Color.White,
    secondaryContainer = surfaceSunken, onSecondaryContainer = text,
    tertiary = accentInk, onTertiary = if (dark) accentText else Color.White,
    background = bg, onBackground = text, surface = bg, onSurface = text,
    surfaceVariant = surfaceSunken, onSurfaceVariant = textMuted, surfaceTint = Color.Transparent,
    surfaceContainerLowest = surfaceSunken, surfaceContainerLow = surfaceRaised, surfaceContainer = surface,
    surfaceContainerHigh = surfaceRaised, surfaceContainerHighest = surfaceSunken,
    outline = lineStrong, outlineVariant = line, error = danger, onError = dangerText,
)

@Composable
fun FrequencyTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val colours = if (dark) Dark else Light
    CompositionLocalProvider(LocalPalette provides colours) {
        MaterialTheme(colorScheme = colours.scheme(), typography = BrandType, shapes = BrandShapes, content = content)
    }
}
