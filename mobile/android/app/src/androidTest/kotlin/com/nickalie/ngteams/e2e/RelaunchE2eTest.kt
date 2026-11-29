package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * A new process after [FirstRunE2eTest]: the facade read the confirmation from the files of the app, so the app
 * starts on the next screen. It fails when it runs alone on a device with no app data.
 */
@RunWith(AndroidJUnit4::class)
class RelaunchE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun aNewProcessStartsOnTheNextScreen() {
        compose.waitForTag("start-next")
        compose.onNodeWithText("Your choices are saved").assertIsDisplayed()
        compose.onNodeWithTag("first-run").assertDoesNotExist()
    }
}
