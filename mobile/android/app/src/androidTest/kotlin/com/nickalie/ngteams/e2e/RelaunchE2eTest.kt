package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * A new process after [TwoAccountsE2eTest]: both accounts are still signed in. Their tokens are sealed with the key in
 * the Android Keystore, and the facade opens them again: each account starts its engine. It needs the app data that
 * the classes before it leave.
 */
@RunWith(AndroidJUnit4::class)
class RelaunchE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun bothAccountsAreStillSignedInAfterARestart() {
        compose.waitForTag("accounts")
        compose.waitForText("Alex Example")
        val mobile = facade()
        val accounts = runBlocking { mobile.accounts() }
        assertEquals(listOf(Harness.user, Harness.peer), accounts.map { it.upn })
        // a sealed token that does not open signs the account out: this call would throw MobileException.SignedOut
        for (account in accounts) runBlocking { mobile.account(account.id) }

        compose.onNodeWithTag("account-signed-out").assertDoesNotExist()
        compose.onNodeWithTag("rail-account-1").performClick()
        compose.waitForText("Sam Example")
        compose.onNodeWithText("Sam Example").assertIsDisplayed()
        compose.onNodeWithTag("account-signed-out").assertDoesNotExist()
    }
}
