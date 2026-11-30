package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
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
 * The notice of the first run in each theme of the desktop: the line of a save that failed. The shots show only the
 * sheet, so that the line is easy to read. SignInShotTest has the notice of a confirmation that holds only for this
 * run.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = RobolectricDeviceQualifiers.Pixel7, sdk = [36])
class FirstRunNoticeShotTest(
    private val key: String,
) {
    @get:Rule
    val compose = createComposeRule()

    private val choices = FirstRunChoices(sendTyping = true, sendReadReceipts = true, sendPresence = true)

    @Test
    fun aSaveThatFailed() {
        val theme = themes().first { it.key == key }
        val status = FirstRunStatus(confirmed = false, choices = choices, held = false)
        compose.setContent {
            NgTeamsTheme(theme) { StartScreen(status, onChoose = {}, onConfirm = {}, unsaved = true) }
        }
        compose.onNodeWithTag("first-run-unsaved").assertIsDisplayed()
        compose.onNodeWithTag("first-run").captureRoboImage("src/test/screenshots/first-run-unsaved_$key.png")
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun keys(): List<Array<Any>> = DESKTOP_THEME_KEYS.map { arrayOf(it) }
    }
}
