package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * A rotation (a new activity) keeps a later sign-in open with what the user typed, and keeps the form of a new
 * password with its value. Each test cancels, so the user of the new password still must change it.
 */
@RunWith(AndroidJUnit4::class)
class RotationLaterE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun aRotationKeepsALaterSignInOpen() {
        compose.waitForTag("accounts")
        compose.waitForShown("Alex Example")
        compose.onNodeWithTag("rail-add-account").performClick()
        compose.waitForTag("sign-in-cancel")
        compose.type("server", Harness.ownOrigin)
        compose.type("user", Harness.peer)
        compose.shot("rotation-later-before")
        compose.activityRule.scenario.recreate()
        compose.waitForTag("sign-in-cancel")
        compose.shot("rotation-later-after")
        compose.onNodeWithTag("sign-in-server").assertTextContains(Harness.ownOrigin)
        compose.onNodeWithTag("sign-in-user").assertTextContains(Harness.peer)
        compose.onNodeWithTag("sign-in-cancel").performClick()
        compose.waitForTag("accounts")
    }

    @Test
    fun aRotationKeepsTheNewPasswordForm() {
        compose.waitForTag("accounts")
        compose.waitForShown("Alex Example")
        compose.onNodeWithTag("rail-add-account").performClick()
        compose.fillSignIn(Harness.ownOrigin, Harness.changeUser, Harness.password)
        compose.send()
        compose.waitForText("Choose a new password")
        compose.type("new-password", "a rotation password")
        compose.shot("rotation-new-password-before")
        compose.activityRule.scenario.recreate()
        compose.waitForText("Choose a new password")
        compose.shot("rotation-new-password-after")
        compose.onNodeWithTag("sign-in-new-password").assertTextContains("a rotation password")
        compose.onNodeWithTag("sign-in-back").performClick()
        compose.waitForTag("sign-in-cancel")
        compose.onNodeWithTag("sign-in-cancel").performClick()
        compose.waitForTag("accounts")
    }
}
