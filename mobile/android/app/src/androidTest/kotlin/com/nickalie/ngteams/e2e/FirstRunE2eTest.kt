package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The first start of the app on a device with no app data: the first-run screen shows, and "Confirm" shows the next
 * screen. The app has no sign-in choice yet, so the next screen says that sign-in comes later.
 * scripts/android-e2e.sh runs this class first, then [RelaunchE2eTest] in a new process.
 */
@RunWith(AndroidJUnit4::class)
class FirstRunE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun theFirstRunScreenShowsAndConfirmShowsTheNextScreen() {
        compose.waitForTag("first-run")
        compose.onNodeWithTag("start-app-name").assertIsDisplayed()
        compose
            .onNodeWithTag("first-run-confirm")
            .performScrollTo()
            .assertIsDisplayed()
            .performClick()

        compose.waitForTag("start-next")
        compose.onNodeWithText("Your choices are saved").assertIsDisplayed()
        compose.onNodeWithText("Sign-in to an account comes in a later version of this app.").assertIsDisplayed()
        compose.onNodeWithTag("first-run").assertDoesNotExist()
    }
}
