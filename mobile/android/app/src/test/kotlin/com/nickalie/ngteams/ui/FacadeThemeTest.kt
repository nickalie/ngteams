package com.nickalie.ngteams.ui

import androidx.compose.material3.Text
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import com.nickalie.ngteams.FacadeTheme
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.theme.DARK_KEY
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The theme that the facade gives replaces the default theme of the system mode (light here). */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class FacadeThemeTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun theThemeOfTheFacadeReplacesTheDefault() {
        val saved = themes().first { it.key == DARK_KEY }
        compose.setContent {
            FacadeTheme({ saved }) { Text(LocalTeamsPalette.current.key) }
        }
        compose.onNodeWithText(DARK_KEY).assertIsDisplayed()
    }
}
