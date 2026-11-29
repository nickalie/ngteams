package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import com.github.takahirom.roborazzi.RobolectricDeviceQualifiers
import com.github.takahirom.roborazzi.captureRoboImage
import com.nickalie.ngteams.DESKTOP_THEME_KEYS
import com.nickalie.ngteams.core.ffi.FirstRunChoices
import com.nickalie.ngteams.core.ffi.FirstRunStatus
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.start.StartScreen
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * The start screen in each theme of the desktop: the first run with a switch off, and the screen after "Confirm". Each
 * theme is light or dark, so it has one shot of each.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = RobolectricDeviceQualifiers.Pixel7, sdk = [36])
class StartScreenShotTest(
    private val key: String,
) {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun startScreen() {
        val theme = themes().first { it.key == key }
        val status = FirstRunStatus(confirmed = false, choices = FirstRunChoices(true, false, true), held = false)
        compose.setContent {
            NgTeamsTheme(theme) { StartScreen(status, onChoose = {}, onConfirm = {}) }
        }
        compose.onNodeWithText("ngteams").assertIsDisplayed()
        compose.onNodeWithText("What this app sends on its own").assertIsDisplayed()
        compose.onNodeWithTag("first-run-calls").assertIsDisplayed()
        compose.onNodeWithTag("first-run-confirm").assertIsDisplayed()
        compose.onNodeWithTag("start").captureRoboImage("src/test/screenshots/start_$key.png")
    }

    @Test
    fun afterConfirm() {
        val theme = themes().first { it.key == key }
        val status = FirstRunStatus(confirmed = true, choices = FirstRunChoices(true, true, true), held = false)
        compose.setContent {
            NgTeamsTheme(theme) { StartScreen(status, onChoose = {}, onConfirm = {}) }
        }
        compose.onNodeWithTag("start-next").assertIsDisplayed()
        compose.onNodeWithTag("start").captureRoboImage("src/test/screenshots/start-confirmed_$key.png")
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun keys(): List<Array<Any>> = DESKTOP_THEME_KEYS.map { arrayOf(it) }
    }
}
