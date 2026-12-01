package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import com.nickalie.ngteams.core.ffi.MobileException
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The account menu: "Sign out" keeps the account, signed out, until it signs in again with its password; "Sign out
 * and remove" takes it off the rail and off the device.
 */
@RunWith(AndroidJUnit4::class)
class SignOutE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun aSignOutKeepsTheAccountUntilItSignsInAgainAndARemovalTakesItAway() {
        compose.waitForTag("accounts")
        compose.waitForShown("Alex Example")
        val mobile = facade()
        val alex = runBlocking { mobile.accounts() }.first { it.upn == Harness.user }

        compose.onNodeWithTag("rail-status").performClick()
        compose.waitForTag("account-menu-sign-out")
        compose.onNodeWithTag("account-menu-sign-out").performClick()
        compose.waitForTag("account-signed-out")
        assertThrows(MobileException.SignedOut::class.java) { runBlocking { mobile.account(alex.id) } }

        compose.onNodeWithTag("account-sign-in").performClick()
        compose.waitForText("Enter your password to sign in again.")
        compose.onNodeWithText(Harness.ownOrigin).assertIsDisplayed()
        compose.type("password", Harness.password)
        compose.send()
        compose.waitForTag("accounts")
        compose.waitForNoTag("account-signed-out")
        runBlocking { mobile.account(alex.id) }

        // Casey, added last, is the fourth on the rail
        compose.onNodeWithTag("rail-account-3").performClick()
        compose.waitForShown("Casey Example")
        compose.onNodeWithTag("rail-status").performClick()
        compose.waitForTag("account-menu-remove")
        compose.onNodeWithTag("account-menu-remove").performClick()
        compose.waitForNoTag("rail-account-3")
        compose.waitForShown("Alex Example")
        val left = runBlocking { mobile.accounts() }.map { it.upn }
        assertEquals(3, left.size)
        assertFalse(Harness.changeUser in left)
    }
}
