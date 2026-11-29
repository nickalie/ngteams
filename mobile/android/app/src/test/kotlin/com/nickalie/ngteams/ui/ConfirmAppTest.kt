package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.nickalie.ngteams.MainActivity
import com.nickalie.ngteams.NoKeyPlatform
import com.nickalie.ngteams.core.ffi.FirstRunChoices
import com.nickalie.ngteams.core.ffi.Mobile
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File
import com.nickalie.ngteams.core.ffi.Config as FacadeConfig

/**
 * "Confirm" in the activity, through the real facade: the facade keeps the choices and the confirmation, and a new
 * activity shows what follows the first run. This class has one test, because the confirmation stays in the facade
 * that the JVM shares.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [36])
class ConfirmAppTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun confirmIsSavedInTheFacadeAndANewActivityShowsWhatFollows() {
        val presence = "first-run-send-presence"
        compose.waitUntil { compose.onAllNodesWithTag(presence).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag(presence).performClick()
        compose.onNodeWithTag("first-run-confirm").performScrollTo().performClick()

        val mobile = facade()
        compose.waitUntil { runBlocking { mobile.firstRun().confirmed } }
        val status = runBlocking { mobile.firstRun() }
        assertEquals(FirstRunChoices(sendTyping = true, sendReadReceipts = true, sendPresence = false), status.choices)
        compose.onNodeWithText("Your choices are saved").assertIsDisplayed()

        compose.activityRule.scenario.recreate()

        compose.waitUntil { compose.onAllNodesWithTag("start-next").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("Your choices are saved").assertIsDisplayed()
        compose.onNodeWithTag("first-run").assertDoesNotExist()
    }

    /** The facade that the activity started: a second start gives the same one. */
    private fun facade(): Mobile {
        val filesDir = compose.activity.filesDir
        return Mobile.start(FacadeConfig(filesDir.absolutePath, File(filesDir, "logs").absolutePath, NoKeyPlatform))
    }
}
