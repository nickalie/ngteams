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
 * The first start of the app on a device with no app data: the first-run screen shows, and "Confirm" shows the
 * sign-in of the first account, which has no way back. scripts/android-e2e.sh runs this class first.
 */
@RunWith(AndroidJUnit4::class)
class FirstRunE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun theFirstRunScreenShowsAndConfirmShowsTheSignIn() {
        compose.waitForTag("first-run")
        compose.onNodeWithTag("start-app-name").assertIsDisplayed()
        compose
            .onNodeWithTag("first-run-confirm")
            .performScrollTo()
            .assertIsDisplayed()
            .performClick()

        compose.waitForTag("sign-in")
        compose.onNodeWithText("Sign in to Teams").assertIsDisplayed()
        compose
            .onNodeWithText("Enter your work account. Microsoft's sign-in opens in a window of its own.")
            .assertIsDisplayed()
        compose.onNodeWithTag("sign-in-cancel").assertDoesNotExist()
        compose.onNodeWithTag("first-run").assertDoesNotExist()
    }
}
