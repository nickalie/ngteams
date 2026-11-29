package com.nickalie.ngteams

import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.theme.CONTROL_CONTRAST
import com.nickalie.ngteams.ui.theme.DARK_KEY
import com.nickalie.ngteams.ui.theme.LIGHT_KEY
import com.nickalie.ngteams.ui.theme.argb
import com.nickalie.ngteams.ui.theme.colorScheme
import com.nickalie.ngteams.ui.theme.contrast
import com.nickalie.ngteams.ui.theme.defaultTheme
import com.nickalie.ngteams.ui.theme.teamsPalette
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The keys of the desktop picker (crates/teams-theme), in its order. */
val DESKTOP_THEME_KEYS =
    listOf("teams-light", "teams-dark", "high-contrast", "solarized-light", "solarized-dark", "nord", "dracula")

class ThemeCatalogTest {
    @Test
    fun theCatalogHasTheKeysOfTheDesktop() {
        assertEquals(DESKTOP_THEME_KEYS, themes().map { it.key })
    }

    @Test
    fun theDefaultsFollowTheSystemMode() {
        assertEquals(LIGHT_KEY, defaultTheme(systemDark = false).key)
        assertEquals(DARK_KEY, defaultTheme(systemDark = true).key)
        assertFalse(defaultTheme(systemDark = false).dark)
        assertTrue(defaultTheme(systemDark = true).dark)
    }

    @Test
    fun theColorSchemeTakesThePalette() {
        for (theme in themes()) {
            val scheme = theme.colorScheme()
            assertEquals(argb(theme.brand), scheme.primary)
            assertEquals(argb(theme.onBrand), scheme.onPrimary)
            assertEquals(argb(theme.background), scheme.background)
            assertEquals(argb(theme.surface), scheme.surface)
            assertEquals(argb(theme.foreground), scheme.onSurface)
            assertEquals(argb(theme.border), scheme.outline)
            assertEquals(argb(theme.selected), scheme.secondaryContainer)
            val palette = theme.teamsPalette()
            assertEquals(theme.depth, palette.depth)
            assertEquals(argb(theme.rail), palette.rail)
            assertEquals(argb(theme.frameStart), palette.frameStart)
        }
    }

    @Test
    fun onlyHighContrastIsFlat() {
        assertEquals(listOf("high-contrast"), themes().filterNot { it.depth }.map { it.key })
    }

    @Test
    fun anOffSwitchShowsOnTheSheetInEachTheme() {
        for (theme in themes()) {
            val track = theme.teamsPalette().offSwitch
            val ratio = contrast(track, argb(theme.surface))
            assertTrue("${theme.key}: $ratio", ratio >= CONTROL_CONTRAST)
        }
        val solarizedDark = themes().first { it.key == "solarized-dark" }
        assertEquals(argb(solarizedDark.foreground), solarizedDark.teamsPalette().offSwitch)
        val light = themes().first { it.key == LIGHT_KEY }
        assertEquals(argb(light.mutedForeground), light.teamsPalette().offSwitch)
    }
}
