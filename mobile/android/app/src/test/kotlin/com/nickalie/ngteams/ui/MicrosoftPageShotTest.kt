package com.nickalie.ngteams.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import com.github.takahirom.roborazzi.RobolectricDeviceQualifiers
import com.github.takahirom.roborazzi.captureRoboImage
import com.nickalie.ngteams.DESKTOP_THEME_KEYS
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.signin.MicrosoftPageScreen
import com.nickalie.ngteams.ui.signin.PageStatus
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * The sign-in window of a Microsoft 365 sign-in in each theme of the desktop: its title and close button over the
 * page, while the page loads and after it did not load. The page itself is Microsoft's: a white box stands in for it.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = RobolectricDeviceQualifiers.Pixel7, sdk = [36])
class MicrosoftPageShotTest(
    private val key: String,
) {
    @get:Rule
    val compose = createComposeRule()

    private fun shoot(
        status: PageStatus,
        name: String,
    ) {
        val theme = themes().first { it.key == key }
        compose.setContent {
            NgTeamsTheme(theme) {
                MicrosoftPageScreen(status, onClose = {}) {
                    Box(Modifier.fillMaxSize().background(Color.White))
                }
            }
        }
        compose.onNodeWithTag("ms-page").captureRoboImage("src/test/screenshots/${name}_$key.png")
    }

    @Test
    fun loading() {
        shoot(PageStatus.Loading, "ms-page-loading")
        compose.onNodeWithText("Sign in to Microsoft Teams").assertIsDisplayed()
        compose.onNodeWithText("Loading the sign-in page…").assertIsDisplayed()
    }

    @Test
    fun notLoaded() {
        shoot(PageStatus.Failed("net::ERR_TUNNEL_CONNECTION_FAILED"), "ms-page-failed")
        compose.onNodeWithText("The sign-in page didn't load: net::ERR_TUNNEL_CONNECTION_FAILED").assertIsDisplayed()
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun keys(): List<Array<Any>> = DESKTOP_THEME_KEYS.map { arrayOf(it) }
    }
}
