package com.nickalie.ngteams.e2e

import android.os.SystemClock
import android.util.Base64
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

private const val STAY = "stay@example.test"
private const val PAGE_MILLIS = 30_000L

/** The time after the page starts in which the desktop says that a page of a refused certificate did not load. */
private const val REFUSED_MILLIS = 10_000L

private const val CLOSED = "the sign-in stored nothing: the sign-in window was closed before the sign-in finished"

/**
 * A page whose certificate a certificate authority that the facade does not trust signed: as on the desktop, the window
 * says that the page did not load, and its close stores nothing. Made-up accounts only. It runs last, with the
 * accounts of the classes before it.
 */
@RunWith(AndroidJUnit4::class)
class MicrosoftSignInCertificateE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    private fun pageShown(): Boolean =
        runCatching { compose.onAllNodesWithTag("ms-page").fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

    @Test
    fun aCertificateOfAnotherAuthoritySaysThePageDidNotLoadAndStoresNothing() {
        compose.waitForTag("accounts")
        // the own server's certificate authority did not sign the made-up Entra's certificate
        val ownCa = String(Base64.decode(Harness.caPem, Base64.DEFAULT))
        runBlocking { facade().useTestMicrosoft(Harness.entraOrigin, ownCa) }
        compose.onNodeWithTag("rail-add-account").performClick()
        compose.waitForTag("sign-in-kind-microsoft")
        compose.type("account", STAY)
        compose.send()
        compose.waitUntil(PAGE_MILLIS) { pageShown() }
        SystemClock.sleep(REFUSED_MILLIS)
        compose.shot("ms-bad-certificate")
        compose.waitForText("The sign-in page didn't load:", substring = true)
        compose.onNodeWithTag("ms-page-close").performClick()
        compose.waitUntil(PAGE_MILLIS) { !pageShown() }
        compose.waitForText(CLOSED)
        compose.onNodeWithTag("sign-in-cancel").performScrollTo().performClick()
        compose.waitForTag("accounts")
        assertTrue(runBlocking { facade().accounts() }.none { it.upn == STAY })
    }
}
