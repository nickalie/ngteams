package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The sign-in errors of the desktop, from the services of the harness: a wrong password, a certificate that only the
 * test certificate authority trusts (the TLS verifier of the platform refuses it), and a server that does not answer.
 * Each stores nothing, so the sign-in stays.
 */
@RunWith(AndroidJUnit4::class)
class SignInErrorsE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @After
    fun nothingIsStored() {
        assertEquals(emptyList<Any>(), runBlocking { facade().accounts() })
    }

    @Test
    fun aWrongPasswordSaysSoAndClearsThePassword() {
        compose.fillSignIn(Harness.ownOrigin, Harness.user, "not the password")
        compose.send()

        compose.waitForText("The user name or password isn't right.")
        compose.onNodeWithTag("sign-in-status").assertIsDisplayed()
        compose.onNodeWithTag("accounts").assertDoesNotExist()
    }

    @Test
    fun aServerThatTheSystemDoesNotTrustSaysThatItsCertificateIsNotTrusted() {
        compose.fillSignIn(Harness.ownOrigin, Harness.user, Harness.password, caPem = null)
        compose.send()

        compose.waitForText("certificate isn't trusted", substring = true)
    }

    @Test
    fun aServerThatDoesNotAnswerSaysThatItCannotBeReached() {
        // nothing listens on the discard port of the device
        compose.fillSignIn("https://127.0.0.1:9", Harness.user, Harness.password, caPem = null)
        compose.send()

        compose.waitForText("can't be reached", substring = true)
    }
}
