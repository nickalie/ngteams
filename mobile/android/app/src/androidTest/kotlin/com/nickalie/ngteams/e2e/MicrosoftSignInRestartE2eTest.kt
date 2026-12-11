package com.nickalie.ngteams.e2e

import android.content.Intent
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.nickalie.ngteams.MainActivity
import com.nickalie.ngteams.startFacade
import com.nickalie.ngteams.ui.signin.EXTRA_PAGE
import com.nickalie.ngteams.ui.signin.SignInActivity
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.BeforeClass
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** What a log may never hold: the made-up Entra's codes and tokens, and the PKCE verifier's field. */
private val SECRETS =
    listOf(
        "made-up-access-token",
        "made-up-refresh-token",
        "made-up-skypetoken",
        "made-up-code-",
        "code_verifier",
        "bWFkZS11cC1zaWduYXR1cmU",
    )

/** The window shows for less than this after a start with a page that the process does not know. */
private const val STALE_MILLIS = 10_000L

/**
 * A new process after the Microsoft 365 sign-ins: the Microsoft account and the own-server accounts show side by
 * side and each opens; a sign-in window that the system restores after a process death closes at once and stores
 * nothing; and neither logcat nor the app's diagnostic log holds a code or a token of the made-up Entra. It runs after
 * [MicrosoftSignInScenariosE2eTest], with its accounts.
 */
@RunWith(AndroidJUnit4::class)
class MicrosoftSignInRestartE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun aMicrosoftAndAnOwnServerAccountShowSideBySide() {
        compose.waitForTag("accounts")
        val mobile = facade()
        val accounts = runBlocking { mobile.accounts() }
        val morgan = accounts.indexOfFirst { it.upn == Harness.msUser }
        val alex = accounts.indexOfFirst { it.upn == Harness.user }
        assertTrue(morgan >= 0 && alex >= 0)
        assertEquals(null, accounts[morgan].server)
        assertTrue(accounts[alex].server != null)
        // a sealed token that does not open signs the account out: this call would throw MobileException.SignedOut
        runBlocking { mobile.account(accounts[morgan].id) }
        runBlocking { mobile.account(accounts[alex].id) }

        compose.onNodeWithTag("rail-account-$morgan").performClick()
        compose.waitForShown("Morgan Example")
        compose.onNodeWithTag("account-signed-out").assertDoesNotExist()
        compose.waitForTag("chat-row-0")
        compose.shot("ms-side-by-side-microsoft")
        compose.onNodeWithTag("rail-account-$alex").performClick()
        compose.waitForShown("Alex Example")
        compose.waitForText("Sam Example")
        compose.shot("ms-side-by-side-own")
    }

    @Test
    fun aRestoredWindowOfAnEndedProcessClosesAndStoresNothing() {
        compose.waitForTag("accounts")
        val before = runBlocking { facade().accounts() }.map { it.id }
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        // as the system starts the window again after a process death: its page id is of the ended process
        context.startActivity(
            Intent(context, SignInActivity::class.java)
                .putExtra(EXTRA_PAGE, "page-of-an-ended-process")
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
        )
        compose.waitUntil(STALE_MILLIS) {
            runCatching { compose.onAllNodesWithTag("accounts").fetchSemanticsNodes().isNotEmpty() }
                .getOrDefault(false) &&
                runCatching { compose.onAllNodesWithTag("ms-page").fetchSemanticsNodes().isEmpty() }
                    .getOrDefault(false)
        }
        compose.shot("ms-restored-window-closed")
        assertEquals(before, runBlocking { facade().accounts() }.map { it.id })
    }

    @Test
    fun noLogHoldsACodeOrAToken() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val logcat =
            instrumentation.uiAutomation.executeShellCommand("logcat -d -b all").let { pipe ->
                android.os.ParcelFileDescriptor
                    .AutoCloseInputStream(pipe)
                    .bufferedReader()
                    .use { it.readText() }
            }
        val app = appLogLines()
        val evidence = checkNotNull(instrumentation.targetContext.getExternalFilesDir("qa-shots"))
        File(evidence, "logcat.txt").writeText(logcat)
        File(evidence, "app-log.txt").writeText(app.joinToString("\n"))
        assertTrue("logcat is empty", logcat.isNotBlank())
        assertTrue("the app log is empty", app.isNotEmpty())
        for (secret in SECRETS) {
            assertTrue("logcat holds $secret", secret !in logcat)
            assertTrue("the app log holds $secret", app.none { secret in it })
        }
    }

    companion object {
        /**
         * Before the activity starts its runs: a new process signs in at Microsoft, and the made-up account's region
         * names the made-up Entra. The app's own start of the facade, so its platform seals the tokens.
         */
        @JvmStatic
        @BeforeClass
        fun useTheMadeUpEntra() {
            val context = InstrumentationRegistry.getInstrumentation().targetContext
            startFacade(context).useTestMicrosoft(Harness.entraOrigin, Harness.entraCaPem)
        }
    }
}
