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
    )
