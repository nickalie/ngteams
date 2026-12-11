package com.nickalie.ngteams.e2e

import android.app.UiAutomation
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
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
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

private const val STAY = "stay@example.test"
private const val FEDERATED = "federated@example.test"
private const val IDP_HOST = "idp.example.test"

/** The account whose code the made-up Entra's token endpoint refuses. */
private const val TOKEN_REFUSED = "refused@example.test"

private const val PAGE_MILLIS = 30_000L

/** How long a close takes at most when its click does not miss. */
private const val CLICK_MILLIS = 5_000L

private const val CLOSED = "the sign-in stored nothing: the sign-in window was closed before the sign-in finished"
private const val STORED_NOTHING = "the sign-in stored nothing:"

/**
 * The QA scenarios of the Microsoft 365 sign-in against the made-up Entra of the harness, as a user does them: the
 * choice and the work account check, a refused host in the diagnostic log and its dialog, a failed token answer, and a
 * rotation while the window shows. Each failure ends with the desktop's text and no signed-in account; an entry that
 * the user added a host to stays, signed out. Made-up accounts only. It runs after [MicrosoftSignInE2eTest], with its
 * accounts.
 */
@RunWith(AndroidJUnit4::class)
class MicrosoftSignInScenariosE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Before
    fun accounts() {
        compose.waitForTag("accounts")
    }

    private fun openForm() {
        compose.onNodeWithTag("rail-add-account").performClick()
        compose.waitForTag("sign-in-kind-microsoft")
    }

    private fun signIn(account: String) {
        openForm()
        compose.type("account", account)
        compose.send()
        waitForPage(shown = true)
    }

    private fun waitForPage(shown: Boolean) {
        compose.waitUntil(PAGE_MILLIS) {
            runCatching { compose.onAllNodesWithTag("ms-page").fetchSemanticsNodes().isNotEmpty() == shown }
                .getOrDefault(false)
        }
    }

    /** Closes the window; a click again if it still shows: a click during a relayout after a rotation can miss. */
    private fun close() {
        compose.onNodeWithTag("ms-page-close").performClick()
        val gone =
            runCatching {
                compose.waitUntil(CLICK_MILLIS) { compose.onAllNodesWithTag("ms-page").fetchSemanticsNodes().isEmpty() }
            }.isSuccess
        // the window can also go in the meantime: then there is nothing to click
        if (!gone) runCatching { compose.onNodeWithTag("ms-page-close").performClick() }
        waitForPage(shown = false)
    }

    private fun cancel() {
        compose.onNodeWithTag("sign-in-cancel").performScrollTo().performClick()
        compose.waitForTag("accounts")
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

    /** The app log's lines of a refused request to the identity provider's host. */
    private fun refusals(): List<String> = appLogLines().filter { IDP_HOST in it && "\"verdict\":\"deny\"" in it }

    private fun assertNoAccount(upn: String) {
        assertTrue(runBlocking { facade().accounts() }.none { it.upn == upn })
    }

    @Test
    fun theChoiceAndTheWorkAccountCheckAreTheDesktops() {
        openForm()
        compose.onNodeWithText("Microsoft 365").assertExists()
        compose.onNodeWithText("Own server").assertExists()
        compose.waitForText("Enter your work account. Microsoft's sign-in opens in a window of its own.")
        compose.type("account", "not an account")
        compose.send()
        compose.waitForText("Enter your work account, like name@company.com")
        compose.shot("ms-form-not-an-account")
        compose.chooseOwn()
        compose.waitForTag("sign-in-server")
        compose.onNodeWithTag("sign-in-kind-microsoft").performClick()
        compose.waitForTag("sign-in-account")
        cancel()
    }

    @Test
    fun aRefusedHostIsLoggedAndAddedOnConsentAndItsEntryKeepsIt() {
        runBlocking { facade().useTestMicrosoft(Harness.entraOrigin, Harness.entraCaPem) }
        signIn(FEDERATED)
        compose.waitForNoTag("ms-page-status")
        // the made-up page goes to its identity provider 300 ms after it shows: close it only after the refusal
        compose.waitUntil(PAGE_MILLIS) { refusals().isNotEmpty() }
        close()
        compose.waitForTag("ms-host-dialog")
        compose.shot("ms-refused-host-dialog")
        assertNoAccount(FEDERATED)
        // the host goes to the account's bound and the sign-in starts again: its close names no host
        val before = refusals().size
        compose.onNodeWithTag("ms-host-add").performClick()
        waitForPage(shown = true)
        compose.waitForNoTag("ms-page-status")
        // the page goes to the host again: close it only after that request is decided
        compose.waitUntil(PAGE_MILLIS) { refusals().size > before }
        close()
        compose.waitForText(CLOSED)
        compose.waitForNoTag("ms-host-dialog")
        compose.shot("ms-refused-host-text")
        cancel()
        // the entry keeps the added host for its next sign-in, and shows on the rail signed out
        val accounts = runBlocking { facade().accounts() }
        val kept = accounts.single { it.upn == FEDERATED }
        assertTrue(!kept.signedIn)
        compose.waitForTag("rail-account-${accounts.indexOf(kept)}")
        compose.shot("ms-refused-host-cancelled")
        runBlocking { facade().remove(kept.id) }
        val denied = refusals()
        assertTrue("no deny of $IDP_HOST in the app log", denied.isNotEmpty())
        assertTrue(denied.none { "made-up=1" in it })
        assertEquals(0, Harness.decoyHits())
    }

    @Test
    fun aFailedTokenAnswerStoresNothing() {
        runBlocking { facade().useTestMicrosoft(Harness.entraOrigin, Harness.entraCaPem) }
        signIn(TOKEN_REFUSED)
        // the made-up page sends its form at once: the redirect closes the window, then the token endpoint refuses
        waitForPage(shown = false)
        compose.waitForText(STORED_NOTHING, substring = true)
        compose.shot("ms-token-refused")
        cancel()
        assertNoAccount(TOKEN_REFUSED)
    }

    @Test
    fun aRotationKeepsThePageAndItsSignIn() {
        runBlocking { facade().useTestMicrosoft(Harness.entraOrigin, Harness.entraCaPem) }
        val automation = InstrumentationRegistry.getInstrumentation().uiAutomation
        try {
            signIn(STAY)
            compose.waitForNoTag("ms-page-status")
            val before = checkNotNull(shownPage())
            compose.shot("ms-page-portrait")
            automation.setRotation(UiAutomation.ROTATION_FREEZE_90)
            compose.waitForIdle()
            compose.waitUntil(PAGE_MILLIS) { shownPage() != null }
            assertSame(before, shownPage())
            compose.waitForTag("ms-page")
            compose.waitForNoTag("ms-page-status")
            compose.shot("ms-page-landscape")
            automation.setRotation(UiAutomation.ROTATION_FREEZE_0)
            compose.waitForIdle()
            close()
            compose.waitForText(CLOSED)
            cancel()
            assertNoAccount(STAY)
        } finally {
            automation.setRotation(UiAutomation.ROTATION_UNFREEZE)
        }
    }
}

/** The lines of the app's diagnostic log (`files/logs`). */
fun appLogLines(): List<String> {
    val logs = File(InstrumentationRegistry.getInstrumentation().targetContext.filesDir, "logs")
    return logs
        .walk()
        .filter { it.isFile }
        .flatMap { it.readLines(Charsets.UTF_8) }
        .toList()
}
