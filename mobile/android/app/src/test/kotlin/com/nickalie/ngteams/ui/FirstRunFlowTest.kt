package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.nickalie.ngteams.Start
import com.nickalie.ngteams.core.ffi.FirstRunChoices
import com.nickalie.ngteams.core.ffi.FirstRunStatus
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.theme.LIGHT_KEY
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The first run on the start screen: the saved switches, a change, "Confirm", and what follows it. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class FirstRunFlowTest {
    @get:Rule
    val compose = createComposeRule()

    private val waiting = FirstRunStatus(confirmed = false, choices = FirstRunChoices(true, true, true))
    private val chosen = mutableListOf<FirstRunChoices>()
    private val confirmed = mutableListOf<FirstRunChoices>()

    private fun show(
        status: FirstRunStatus,
        choose: suspend (FirstRunChoices) -> Unit = { chosen += it },
        confirm: suspend (FirstRunChoices) -> Unit = { confirmed += it },
    ) {
        val theme = themes().first { it.key == LIGHT_KEY }
        compose.setContent {
            NgTeamsTheme(theme) { Start({ status }, choose, confirm) }
        }
    }

    @Test
    fun confirmSavesTheSwitchesAsSetAndShowsWhatFollows() {
        show(waiting)
        compose
            .onNodeWithTag("first-run-send-typing")
            .assertIsOn()
            .performClick()
            .assertIsOff()
        compose.onNodeWithTag("first-run-send-read-receipts").assertIsOn()
        compose
            .onNodeWithTag("first-run-send-presence")
            .assertIsOn()
            .performClick()
            .assertIsOff()

        compose.onNodeWithTag("first-run-confirm").performScrollTo().performClick()

        compose.waitForIdle()
        assertEquals(listOf(FirstRunChoices(false, true, true), FirstRunChoices(false, true, false)), chosen)
        assertEquals(listOf(FirstRunChoices(false, true, false)), confirmed)
        compose.onNodeWithTag("start-next").assertIsDisplayed()
        compose.onNodeWithText("Your choices are saved").assertIsDisplayed()
        compose.onNodeWithTag("first-run").assertDoesNotExist()
    }

    @Test
    fun theSwitchesStartAsSaved() {
        show(FirstRunStatus(confirmed = false, choices = FirstRunChoices(false, true, false)))
        compose.onNodeWithTag("first-run-send-typing").assertIsOff()
        compose.onNodeWithTag("first-run-send-read-receipts").assertIsOn()
        compose.onNodeWithTag("first-run-send-presence").assertIsOff()
    }

    @Test
    fun aConfirmedFirstRunShowsWhatFollows() {
        show(waiting.copy(confirmed = true))
        compose.onNodeWithTag("start-next").assertIsDisplayed()
        compose.onNodeWithTag("first-run").assertDoesNotExist()
    }

    @Test
    fun aConfirmationThatIsNotSavedKeepsTheScreenAndSaysSo() {
        show(waiting, confirm = { throw MobileException.Failed("settings") })

        compose.onNodeWithTag("first-run-confirm").performScrollTo().performClick()

        compose.onNodeWithTag("first-run-unsaved").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("first-run-confirm").assertExists()
        compose.onNodeWithTag("start-next").assertDoesNotExist()
    }

    @Test
    fun aChangeThatIsNotSavedSaysSo() {
        show(waiting, choose = { throw MobileException.Failed("settings") })

        compose.onNodeWithTag("first-run-send-read-receipts").performClick().assertIsOff()

        compose.onNodeWithTag("first-run-unsaved").performScrollTo().assertIsDisplayed()
    }
}
