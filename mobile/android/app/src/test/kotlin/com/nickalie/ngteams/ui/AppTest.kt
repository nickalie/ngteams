package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.nickalie.ngteams.MainActivity
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * The activity starts the facade and shows the start screen with the first run of the facade; a switch goes to the
 * facade at once, so a new activity shows it as set. FacadeThemeTest checks the theme of the facade.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [36])
class AppTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun theActivityShowsTheStartScreen() {
        compose.onNodeWithText("ngteams").assertIsDisplayed()
        val title = "What this app sends on its own"
        compose.waitUntil { compose.onAllNodesWithText(title).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText(title).assertIsDisplayed()
        compose.onNodeWithTag("first-run-send-typing").assertIsDisplayed()
        compose.onNodeWithTag("first-run-confirm").assertExists()
    }

    @Test
    fun aSwitchStaysAsSetWhenTheActivityIsMadeAgain() {
        val typing = "first-run-send-typing"
        compose.waitUntil { compose.onAllNodesWithTag(typing).fetchSemanticsNodes().isNotEmpty() }
        compose
            .onNodeWithTag(typing)
            .assertIsOn()
            .performClick()
            .assertIsOff()
        compose.waitForIdle()

        compose.activityRule.scenario.recreate()

        compose.waitUntil { compose.onAllNodesWithTag(typing).fetchSemanticsNodes().isNotEmpty() }
        compose
            .onNodeWithTag(typing)
            .assertIsOff()
            .performClick()
            .assertIsOn()
        compose.waitForIdle()
    }
}
