package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import com.nickalie.ngteams.core.ffi.MobileException
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.BeforeClass
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.security.KeyStore

/**
 * The Keystore lost the key of the sealed tokens, after [SignOutE2eTest]: in a new process, each account shows signed
 * out. A sign-in again seals with a new key, and only that account is signed in.
 */
@RunWith(AndroidJUnit4::class)
class LostKeyE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun aLostKeySignsEachAccountOutAndANewSignInWorks() {
        compose.waitForTag("accounts")
        compose.waitForShown("Alex Example")
        compose.waitForTag("account-signed-out")
        val mobile = facade()
        val accounts = runBlocking { mobile.accounts() }
        assertEquals(3, accounts.size)
        for (account in accounts) {
            assertThrows(MobileException.SignedOut::class.java) { runBlocking { mobile.account(account.id) } }
        }

        compose.onNodeWithTag("account-sign-in").performClick()
        compose.waitForText("Enter your password to sign in", substring = true)
        compose.type("password", Harness.password)
        compose.send()
        compose.waitForTag("accounts")
        compose.waitForNoTag("account-signed-out")
        runBlocking { mobile.account(accounts.first { it.upn == Harness.user }.id) }

        compose.onNodeWithTag("rail-account-1").performClick()
        compose.waitForShown("Sam Example")
        compose.waitForTag("account-signed-out")
    }

    companion object {
        /** Before the activity starts: the app has not opened a token yet in this process. */
        @JvmStatic
        @BeforeClass
        fun deleteTheKey() {
            KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.deleteEntry("ngteams-secrets")
        }
    }
}
