package com.nickalie.ngteams.ui.theme

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import com.nickalie.ngteams.core.ffi.ThemeRecord

val LocalTeamsPalette = staticCompositionLocalOf<TeamsPalette> { error("no NgTeamsTheme around this composable") }

/** The theme of the desktop with the key [ThemeRecord.key], over Material 3. */
@Composable
fun NgTeamsTheme(
    theme: ThemeRecord,
    content: @Composable () -> Unit,
) {
    CompositionLocalProvider(LocalTeamsPalette provides theme.teamsPalette()) {
        MaterialTheme(
            colorScheme = theme.colorScheme(),
            typography = Typography(),
            content = content,
        )
    }
}

/** A colour of the facade (`0xAARRGGBB`). */
fun argb(value: UInt): Color = Color(value.toInt())

fun ThemeRecord.colorScheme(): ColorScheme {
    val base = if (dark) darkColorScheme() else lightColorScheme()
    return base.copy(
        primary = argb(brand),
        onPrimary = argb(onBrand),
        primaryContainer = argb(selected),
        onPrimaryContainer = argb(foreground),
        secondary = argb(brand),
        onSecondary = argb(onBrand),
        secondaryContainer = argb(selected),
        onSecondaryContainer = argb(foreground),
        tertiary = argb(accent),
        background = argb(background),
        onBackground = argb(foreground),
        surface = argb(surface),
        onSurface = argb(foreground),
        surfaceVariant = argb(hover),
        onSurfaceVariant = argb(mutedForeground),
        surfaceContainerLowest = argb(surface),
        surfaceContainerLow = argb(surface),
        surfaceContainer = argb(surface),
        surfaceContainerHigh = argb(surface),
        surfaceContainerHighest = argb(surface),
        outline = argb(border),
        outlineVariant = argb(border),
    )
}

fun ThemeRecord.teamsPalette(): TeamsPalette =
    TeamsPalette(
        key = key,
        dark = dark,
        depth = depth,
        mutedForeground = argb(mutedForeground),
        brandHover = argb(brandHover),
        brandActive = argb(brandActive),
        hover = argb(hover),
        selection = argb(selection),
        rail = argb(rail),
        mention = argb(mention),
        frameStart = argb(frameStart),
        frameEnd = argb(frameEnd),
        onFrame = argb(onFrame),
        accent = argb(accent),
        offSwitch = offSwitchTrack(),
    )

/** A control needs 3:1 to what is around it (WCAG 1.4.11). */
const val CONTROL_CONTRAST = 3f

// WCAG adds this luminance to each side for the glare of the screen
private const val FLARE = 0.05f

/** The WCAG contrast ratio of [a] and [b], from 1 to 21. */
fun contrast(
    a: Color,
    b: Color,
): Float {
    val (dark, light) = listOf(a.luminance(), b.luminance()).sorted()
    return (light + FLARE) / (dark + FLARE)
}

// the desktop's off track (`selected`) is below 2:1 to the sheet, too faint for a control
private fun ThemeRecord.offSwitchTrack(): Color {
    val muted = argb(mutedForeground)
    return if (contrast(muted, argb(surface)) >= CONTROL_CONTRAST) muted else argb(foreground)
}
