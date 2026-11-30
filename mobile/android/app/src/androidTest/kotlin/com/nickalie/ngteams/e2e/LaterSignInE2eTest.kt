package com.nickalie.ngteams.e2e

import android.view.KeyEvent
import androidx.compose.ui.test.ComposeTimeoutException
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.nickalie.ngteams.MainActivity
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

private const val SIGN_IN_TITLE = "Sign in to Teams"
private const val SETUP_TITLE = "Create the administrator account"
private const val WRONG_CODE = "AAAAA-AAAAA-AAAAA-AAAAA-AAAAA"

/**
 * The ways back from a later sign-in, after [TwoAccountsE2eTest]: "Cancel" and the back gesture close it, and "Back"
 * and the back gesture go from the form of the first administrator and from the form of a new password to the sign-in
 * form. No form here signs in, so the two accounts stay.
 */
@RunWith(AndroidJUnit4::class)
class LaterSignInE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @After
    fun theTwoAccountsStay() {
        val upns = runBlocking { facade().accounts() }.map { it.upn }
        check(upns == listOf(Harness.user, Harness.peer)) { "the accounts changed: $upns" }
    }

    @Test
    fun cancelClosesALaterSignIn() {
        openSignIn()
        compose.type("server", Harness.ownOrigin)
        hideKeyboard()
        compose.onNodeWithTag("sign-in-cancel").performScrollTo().performClick()

        compose.waitForTag("accounts")
        compose.onNodeWithText("Alex Example").assertIsDisplayed()
        compose.onNodeWithTag("sign-in").assertDoesNotExist()
    }

    @Test
    fun theBackGestureClosesALaterSignIn() {
        openSignIn()
        compose.type("user", Harness.user)
        pressBackUntil(::accountsShow)

        compose.waitForTag("accounts")
        compose.onNodeWithTag("sign-in").assertDoesNotExist()
    }

    @Test
    fun theSetupFormChecksItsCodeAndGoesBackToTheSignIn() {
        openSignIn()
        compose.type("server", Harness.newOrigin)
        compose.pickCa(Harness.newCaPem, "new-server-ca.pem")
        compose.type("user", "root@example.test")
        compose.waitForIdle()
        if (compose.onAllNodesWithText(SETUP_TITLE).fetchSemanticsNodes().isEmpty()) {
            compose.type("password", Harness.password)
            compose.send()
        }
        compose.waitForText(SETUP_TITLE)

        compose.send()
        compose.waitForText("Enter the setup code the server printed when it started.")

        compose.type("code", WRONG_CODE)
        compose.type("user", "root@example.test")
        compose.type("display-name", "Root Example")
        compose.type("new-password", Harness.password)
        compose.type("confirm", Harness.password)
        compose.send()
        compose.waitUntil(WAIT) { compose.onAllNodesWithText(WRONG_CODE).fetchSemanticsNodes().isEmpty() }
        compose.onNodeWithTag("sign-in-status").assertIsDisplayed()
        compose.onNodeWithText(SETUP_TITLE).assertIsDisplayed()

        compose.onNodeWithTag("sign-in-back").performScrollTo().performClick()
        compose.waitForText(SIGN_IN_TITLE)
        compose.onNodeWithTag("sign-in-server").assertTextContains(Harness.newOrigin)
        compose.onNodeWithTag("sign-in-cancel").performScrollTo().performClick()
        compose.waitForTag("accounts")
    }

    @Test
    fun theBackGestureGoesFromTheNewPasswordFormToTheSignIn() {
        openSignIn()
        compose.fillSignIn(Harness.ownOrigin, Harness.changeUser, Harness.password)
        compose.send()
        compose.waitForText("Choose a new password")

        pressBackUntil { compose.onAllNodesWithText(SIGN_IN_TITLE).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("sign-in-user").assertTextContains(Harness.changeUser)
        compose.onNodeWithTag("sign-in-cancel").assertExists()
        pressBackUntil(::accountsShow)
    }

    private fun openSignIn() {
        compose.waitForTag("accounts")
        compose.waitForText("Alex Example")
        compose.onNodeWithTag("rail-add-account").performClick()
        compose.waitForTag("sign-in-cancel")
    }

    /**
     * The back key of the gesture, until [done]. If the keyboard shows, a back only closes it, so the user presses back
     * again: at most three times.
     */
    private fun pressBackUntil(done: () -> Boolean) {
        repeat(BACKS) {
            compose.waitForIdle()
            InstrumentationRegistry.getInstrumentation().sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
            try {
                compose.waitUntil(BACK_WAIT, done)
                return
            } catch (_: ComposeTimeoutException) {
                // the back closed the keyboard only
            }
        }
        check(done()) { "$BACKS backs did not go back" }
    }

    /** Closes the keyboard and waits until it is gone, so that the form does not move under a click. */
    private fun hideKeyboard() {
        compose.activityRule.scenario.onActivity { activity ->
            val window = activity.window
            WindowCompat.getInsetsController(window, window.decorView).hide(WindowInsetsCompat.Type.ime())
        }
        compose.waitUntil(WAIT) { !keyboardShows() }
        compose.waitForIdle()
    }

    private fun keyboardShows(): Boolean {
        var shows = false
        compose.activityRule.scenario.onActivity { activity ->
            val insets = ViewCompat.getRootWindowInsets(activity.window.decorView)
            shows = insets?.isVisible(WindowInsetsCompat.Type.ime()) == true
        }
        return shows
    }

    private fun accountsShow() = compose.onAllNodesWithTag("accounts").fetchSemanticsNodes().isNotEmpty()

    private companion object {
        const val WAIT = 30_000L
        const val BACKS = 3
        const val BACK_WAIT = 3_000L
    }
}
