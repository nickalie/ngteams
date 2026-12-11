package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import com.nickalie.ngteams.Accounts
import com.nickalie.ngteams.core.ffi.OwnSignInEnd
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.accounts.RunEnd
import com.nickalie.ngteams.ui.signin.CaChoice
import com.nickalie.ngteams.ui.theme.LIGHT_KEY
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The accounts with a set of a test: the rail, a switch, "+", a sign-out, a sign-in again and a removal. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class AccountsFlowTest {
    @get:Rule
    val compose = createComposeRule()

    private val alex = account("alex@example.test", "Alex Example")
    private val sam = account("sam@example.test", "Sam Example")

    private fun show(
        set: FakeAccountSet,
        signIns: FakeSignIns = FakeSignIns(),
    ) {
        val theme = themes().first { it.key == LIGHT_KEY }
        compose.setContent {
            NgTeamsTheme(theme) { Accounts(set, signIns, keepCa = { CaChoice("ca.pem", "/ca.pem") }) }
        }
        compose.waitForIdle()
    }

    private fun signIn(
        server: String?,
        user: String?,
    ) {
        compose.ownServer()
        server?.let { compose.onNodeWithTag("sign-in-server").performTextReplacement(it) }
        user?.let { compose.onNodeWithTag("sign-in-user").performTextReplacement(it) }
        compose.onNodeWithTag("sign-in-password").performTextReplacement("correct horse battery")
        compose.onNodeWithTag("sign-in-send").performScrollTo().performClick()
        compose.waitForIdle()
    }

    @Test
    fun withNoAccountTheSignInShowsWithNoWayBackAndTheFirstAccountShowsAfterIt() {
        val set = FakeAccountSet()
        val signIns = FakeSignIns(OwnSignInEnd.Signed(alex))
        show(set, signIns)
        compose.onNodeWithTag("sign-in").assertIsDisplayed()
        compose.onNodeWithTag("sign-in-cancel").assertDoesNotExist()
        set.accounts += alex

        signIn(SERVER, alex.upn)

        compose.onNodeWithTag("accounts").assertIsDisplayed()
        compose.onNodeWithTag("account-name").assertIsDisplayed()
        compose.onNodeWithText("Alex Example").assertIsDisplayed()
        assertEquals(listOf("run ${alex.id}"), set.calls)
    }

    @Test
    fun theRailSwitchesAndAddsAnAccount() {
        val set = FakeAccountSet(alex)
        val signIns = FakeSignIns(OwnSignInEnd.Signed(sam))
        show(set, signIns)
        compose.onNodeWithText("Alex Example").assertIsDisplayed()

        compose.onNodeWithTag("rail-add-account").performClick()
        compose.onNodeWithTag("sign-in-cancel").performScrollTo().performClick()
        compose.onNodeWithText("Alex Example").assertIsDisplayed()

        compose.onNodeWithTag("rail-add-account").performClick()
        set.accounts += sam
        signIn(SERVER, sam.upn)
        compose.onNodeWithTag("account-name").assertIsDisplayed()
        compose.onNodeWithText("Sam Example").assertIsDisplayed()

        compose.onNodeWithTag("rail-account-0").performClick()
        compose.onNodeWithText("Alex Example").assertIsDisplayed()
        compose.onNodeWithTag("rail-account-1").assertIsDisplayed()
        assertEquals(setOf("run ${alex.id}", "run ${sam.id}"), set.calls.toSet())
    }

    @Test
    fun aSignOutShowsTheAccountSignedOutUntilItSignsInAgain() {
        val set = FakeAccountSet(alex)
        val signIns = FakeSignIns(OwnSignInEnd.Signed(alex))
        show(set, signIns)

        compose.onNodeWithTag("rail-status").performClick()
        compose.onNodeWithTag("account-menu-sign-out").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("account-signed-out").assertIsDisplayed()
        compose.onNodeWithText("Signed out: sign in again to use this account").assertIsDisplayed()

        compose.onNodeWithTag("account-sign-in").performClick()
        compose.onNodeWithText("Enter your password to sign in again.").assertIsDisplayed()
        signIn(null, null)
        compose.onNodeWithTag("account-signed-out").assertDoesNotExist()
        assertEquals(
            listOf("run ${alex.id}", "signOut ${alex.id}", "run ${alex.id}"),
            set.calls,
        )
        assertEquals("signIn ${alex.id} $SERVER  ${alex.upn} correct horse battery", signIns.calls.last())
    }

    @Test
    fun anAccountWhoseSessionSignsOutShowsItAndOneThatDidNotStartSaysWhy() {
        val set = FakeAccountSet(alex, sam)
        show(set)
        set.end(alex.id, RunEnd.SignedOut)
        set.end(sam.id, RunEnd.Failed("failed: store"))
        compose.waitForIdle()
        compose.onNodeWithTag("account-signed-out").assertIsDisplayed()
        compose.onNodeWithTag("rail-account-1").performClick()
        compose.onNodeWithText("This account did not start: failed: store").assertIsDisplayed()
    }

    @Test
    fun aRemovalTakesTheAccountAwayAndTheLastOneShowsTheSignIn() {
        val set = FakeAccountSet(alex, sam)
        show(set)
        compose.onNodeWithTag("rail-account-1").performClick()

        compose.onNodeWithTag("rail-status").performClick()
        compose.onNodeWithTag("account-menu-remove").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("Alex Example").assertIsDisplayed()
        compose.onNodeWithTag("rail-account-1").assertDoesNotExist()

        compose.onNodeWithTag("rail-status").performClick()
        compose.onNodeWithTag("account-menu-remove").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("sign-in").assertIsDisplayed()
        compose.onNodeWithTag("sign-in-cancel").assertDoesNotExist()
    }

    @Test
    fun aSignOutOrRemovalThatFailsSaysSo() {
        val set = FakeAccountSet(alex).apply { refuse = true }
        show(set)
        compose.onNodeWithTag("rail-status").performClick()
        compose.onNodeWithTag("account-menu-remove").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("That did not go through. Try again.").assertIsDisplayed()
        compose.onNodeWithText("Alex Example").assertIsDisplayed()
    }
}
