package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

private const val NEW_PASSWORD = "a new password for the e2e test"

/** A user whose password must change: the sign-in shows the form of a new password, which then signs in. */
@RunWith(AndroidJUnit4::class)
class NewPasswordE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun aPasswordThatMustChangeIsReplacedThenSignsIn() {
        compose.waitForTag("accounts")
        compose.onNodeWithTag("rail-add-account").performClick()
        compose.fillSignIn(Harness.ownOrigin, Harness.changeUser, Harness.password)
        compose.send()

        compose.waitForText("Choose a new password")
        compose.onNodeWithText("User name: ${Harness.changeUser}").assertIsDisplayed()
        compose.type("new-password", Harness.password)
        compose.type("confirm", Harness.password)
        compose.send()
        compose.waitForText("Choose a password that isn't the current one.")

        compose.type("new-password", NEW_PASSWORD)
        compose.type("confirm", NEW_PASSWORD)
        compose.send()

        compose.waitForTag("accounts")
        compose.waitForShown("Casey Example")
        compose.onNodeWithTag("rail-account-3").assertDoesNotExist()
    }
}
