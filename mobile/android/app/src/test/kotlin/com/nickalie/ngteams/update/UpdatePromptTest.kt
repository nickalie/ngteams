package com.nickalie.ngteams.update

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.RobolectricDeviceQualifiers
import com.github.takahirom.roborazzi.captureScreenRoboImage
import com.nickalie.ngteams.DESKTOP_THEME_KEYS
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The update dialog over a fake self-update, in each theme of the desktop. */
@OptIn(ExperimentalRoborazziApi::class)
@RunWith(ParameterizedRobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = RobolectricDeviceQualifiers.Pixel7, sdk = [36])
class UpdatePromptTest(
    private val key: String,
) {
    @get:Rule
    val compose = createComposeRule()

    private class FakeUpdate(
        start: UpdateState,
    ) : AppUpdate {
        override val state = MutableStateFlow(start)
        val calls = mutableListOf<String>()

        override fun check() {
            calls += "check"
        }

        override fun install() {
            calls += "install"
            state.value = UpdateState.Working("0.1.0.2")
        }

        override fun confirm() {
            calls += "confirm"
        }

        override fun dismiss() {
            calls += "dismiss"
            state.value = UpdateState.Idle
        }
    }

    private fun show(update: FakeUpdate) {
        val theme = themes().first { it.key == key }
        compose.setContent { NgTeamsTheme(theme) { UpdatePrompt(update) } }
    }

    @Test
    fun theOfferInstallsOnUpdate() {
        val update = FakeUpdate(UpdateState.Available("0.1.0.2"))
        show(update)
        compose.onNodeWithText("ngteams 0.1.0.2 is available. Do you want to install it now?").assertIsDisplayed()
        captureScreenRoboImage("src/test/screenshots/update-available_$key.png")
        compose.onNodeWithText("Update").performClick()
        compose.onNodeWithText("Downloading and checking ngteams 0.1.0.2…").assertIsDisplayed()
        if (key == SHOT_ALL_STATES) captureScreenRoboImage("src/test/screenshots/update-working_$key.png")
        assertEquals(listOf("install"), update.calls)
    }

    @Test
    fun notNowClosesTheOffer() {
        val update = FakeUpdate(UpdateState.Available("0.1.0.2"))
        show(update)
        compose.onNodeWithText("Not now").performClick()
        compose.onNodeWithText("Update available").assertDoesNotExist()
        assertEquals(listOf("dismiss"), update.calls)
    }

    @Test
    fun aWaitingConfirmationOpensAgainOrCancels() {
        val update = FakeUpdate(UpdateState.Confirm("0.1.0.2"))
        show(update)
        compose
            .onNodeWithText(
                "Android must ask you to install ngteams 0.1.0.2. If its prompt is not open, open it again.",
            ).assertIsDisplayed()
        if (key == SHOT_ALL_STATES) captureScreenRoboImage("src/test/screenshots/update-confirm_$key.png")
        compose.onNodeWithText("Open the prompt").performClick()
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithText("Confirm the update").assertDoesNotExist()
        assertEquals(listOf("confirm", "dismiss"), update.calls)
    }

    @Test
    fun aFailureSaysWhy() {
        val update = FakeUpdate(UpdateState.Failed("0.1.0.2", "the APK is not signed with the ngteams key"))
        show(update)
        compose
            .onNodeWithText("ngteams 0.1.0.2 was not installed: the APK is not signed with the ngteams key")
            .assertIsDisplayed()
        if (key == SHOT_ALL_STATES) captureScreenRoboImage("src/test/screenshots/update-failed_$key.png")
        compose.onNodeWithText("OK").performClick()
        assertEquals(listOf("dismiss"), update.calls)
    }

    companion object {
        private const val SHOT_ALL_STATES = "teams-light"

        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun keys(): List<Array<Any>> = DESKTOP_THEME_KEYS.map { arrayOf(it) }
    }
}
