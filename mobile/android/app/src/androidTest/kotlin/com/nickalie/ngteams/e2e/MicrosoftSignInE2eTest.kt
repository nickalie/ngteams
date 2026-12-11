package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.nickalie.ngteams.MainActivity
import com.nickalie.ngteams.ui.signin.SignInActivity
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** The account whose made-up page waits for the person. */
private const val STAY = "stay@example.test"

/** The account whose made-up page goes to its identity provider, off the bound. */
private const val FEDERATED = "federated@example.test"

/** The identity provider's host of [FEDERATED]. */
private const val IDP_HOST = "idp.example.test"

/** A loopback origin where nothing listens on the emulator: the page there does not load. */
private const val DEAD_ORIGIN = "https://127.0.0.1:9"

/** The sign-in window opens and closes on the emulator within some seconds. */
private const val PAGE_MILLIS = 30_000L

private const val CLOSED = "the sign-in stored nothing: the sign-in window was closed before the sign-in finished"

/**
 * The Microsoft 365 sign-in in the app's sign-in window, against the made-up Entra of the harness (the test-support
 * library of the qa build): a page that does not load says so, again after a recreation of the window, and a close
 * stores nothing; a page that goes to an identity provider is refused and the close asks to add its host, then names
 * it; a sign-in catches the redirect, the account's tokens are sealed with the Keystore key, and its chats load from
 * the mock chat service. The made-up Entra refuses the form of a page where WebSockets or WebRTC stay: the
 * sign-in then does not finish. No request of the pages reaches the decoy port off their bound. Made-up accounts
 * only. It runs after [ChatsRestartE2eTest], with its accounts.
 */
@RunWith(AndroidJUnit4::class)
class MicrosoftSignInE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Before
    fun accounts() {
        compose.waitForTag("accounts")
    }

    private fun signIn(account: String) {
        compose.onNodeWithTag("rail-add-account").performClick()
        compose.waitForTag("sign-in-kind-microsoft")
        compose.type("account", account)
        compose.send()
        waitForPage(shown = true)
    }

    /**
     * Waits until the sign-in window shows or went. While one activity gives way to the other, no screen may show:
     * a look then finds nothing and waits on.
     */
    private fun waitForPage(shown: Boolean) {
        compose.waitUntil(PAGE_MILLIS) {
            runCatching { compose.onAllNodesWithTag("ms-page").fetchSemanticsNodes().isNotEmpty() == shown }
                .getOrDefault(false)
        }
    }

    private fun close() {
        compose.onNodeWithTag("ms-page-close").performClick()
        waitForPage(shown = false)
    }

    private fun shownPage(): SignInActivity? {
        var page: SignInActivity? = null
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            page =
                ActivityLifecycleMonitorRegistry
                    .getInstance()
                    .getActivitiesInStage(Stage.RESUMED)
                    .filterIsInstance<SignInActivity>()
                    .firstOrNull()
        }
        return page
    }

    /** Recreates the sign-in window, as a change of the font scale or the locale does: the sign-in goes on. */
    private fun recreatePage() {
        val old = checkNotNull(shownPage())
        InstrumentationRegistry.getInstrumentation().runOnMainSync(old::recreate)
        compose.waitUntil(PAGE_MILLIS) { shownPage().let { it != null && it !== old } }
    }

    private fun cancel() {
        compose.onNodeWithTag("sign-in-cancel").performScrollTo().performClick()
        compose.waitForTag("accounts")
    }

    @Test
    fun aPageThatDoesNotLoadSaysSoAndAClosedPageStoresNothing() {
        runBlocking { facade().useTestMicrosoft(DEAD_ORIGIN, Harness.entraCaPem) }
        signIn(STAY)
        compose.waitForText("The sign-in page didn't load:", substring = true)
        compose.assertDrawn("ms-page-title", "ms-page-close", "ms-page-status")
        compose.shot("ms-page-not-loaded")
        recreatePage()
        compose.waitForText("The sign-in page didn't load:", substring = true)
        compose.assertDrawn("ms-page-title", "ms-page-close", "ms-page-status")
        close()
        compose.waitForText(CLOSED)
        compose.shot("ms-sign-in-closed")
        cancel()
        assertTrue(runBlocking { facade().accounts() }.none { it.upn == STAY })
    }

    @Test
    fun aPageThatGoesToItsIdentityProviderIsRefusedAndTheCloseNamesTheHost() {
        runBlocking { facade().useTestMicrosoft(Harness.entraOrigin, Harness.entraCaPem) }
        signIn(FEDERATED)
        // the made-up page shows, then goes to its identity provider after 300 ms: the guard refuses it
        compose.waitForNoTag("ms-page-status")
        compose.assertDrawn("ms-page-title", "ms-page-close")
        compose.shot("ms-page-federated")
        close()
        compose.waitForTag("ms-host-dialog")
        compose.waitForText("The sign-in went to $IDP_HOST", substring = true)
        compose.shot("ms-host-dialog")
        compose.onNodeWithTag("ms-host-decline").performClick()
        compose.waitForText("the sign-in window refused $IDP_HOST, your organization's sign-in page")
        compose.shot("ms-sign-in-refused")
        cancel()
        assertTrue(runBlocking { facade().accounts() }.none { it.upn == FEDERATED })
        assertEquals(0, Harness.decoyHits())
    }

    @Test
    fun aSignInCatchesTheRedirectAndSealsTheTokens() {
        runBlocking { facade().useTestMicrosoft(Harness.entraOrigin, Harness.entraCaPem) }
        signIn(Harness.msUser)
        // the made-up page sends its form at once: the redirect closes the window
        waitForPage(shown = false)
        compose.waitForTag("accounts")
        compose.waitForShown("Morgan Example")
        // the made-up authz names the mock chat service of the harness
        compose.waitForTag("chat-row-0")
        compose.onNodeWithTag("chat-list-failed").assertDoesNotExist()
        compose.shot("ms-signed-in")

        val morgan = runBlocking { facade().accounts() }.single { it.upn == Harness.msUser }
        assertEquals(null, morgan.server)
        assertTrue(morgan.signedIn)
        val secrets = File(InstrumentationRegistry.getInstrumentation().targetContext.filesDir, "secrets")
        val sealed =
            secrets
                .walk()
                .filter { it.isFile }
                .map { it.readBytes() }
                .toList()
        assertTrue(sealed.isNotEmpty())
        assertTrue(sealed.none { "made-up-refresh-token" in String(it, Charsets.ISO_8859_1) })
        assertEquals(0, Harness.decoyHits())
    }
}
