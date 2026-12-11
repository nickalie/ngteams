package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.nickalie.ngteams.MainActivity
import com.nickalie.ngteams.startFacade
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
import org.junit.BeforeClass
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

private const val PAGE_MILLIS = 30_000L

/**
 * The Microsoft account signs in again while the made-up chat service is down: with no rows, its pane says that the
 * chats did not load and offers "Try again", and "Try again" loads them when the service answers again. Made-up
 * accounts only. It runs after [MicrosoftSignInRestartE2eTest], and leaves the Microsoft account signed in.
 */
@RunWith(AndroidJUnit4::class)
class MicrosoftChatsFailedE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    private fun pageShown(): Boolean =
        runCatching { compose.onAllNodesWithTag("ms-page").fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

    @Test
    fun aFailedCatchUpWithNoRowsSaysSoAndTryAgainLoadsTheChats() {
        compose.waitForTag("accounts")
        val old = runBlocking { facade().accounts() }.single { it.upn == Harness.msUser }
        // a new entry has no rows: its first catch-up is the only source of its chats
        runBlocking { facade().remove(old.id) }
        Harness.peerDoes("chatsvc down")
        try {
            compose.onNodeWithTag("rail-add-account").performClick()
            compose.waitForTag("sign-in-kind-microsoft")
            compose.type("account", Harness.msUser)
            compose.send()
            // the made-up page sends its form at once: the redirect closes the window
            compose.waitUntil(PAGE_MILLIS) { pageShown() }
            compose.waitUntil(PAGE_MILLIS) { !pageShown() }
            compose.waitForShown("Morgan Example")
            compose.waitForTag("chat-list-failed")
            compose.onNodeWithText("We couldn't load your chats").assertExists()
            compose.onNodeWithText("Try again").assertExists()
            compose.onNodeWithTag("chat-list-empty").assertDoesNotExist()
            compose.shot("ms-chats-failed")
        } finally {
            Harness.peerDoes("chatsvc up")
        }
        compose.onNodeWithTag("chat-list-retry").performClick()
        compose.waitForTag("chat-row-0")
        compose.onNodeWithTag("chat-list-failed").assertDoesNotExist()
        compose.shot("ms-chats-loaded-after-retry")
        assertTrue(runBlocking { facade().accounts() }.single { it.upn == Harness.msUser }.signedIn)
    }

    companion object {
        /** Before the activity starts: the new process signs in at the made-up Entra. */
        @JvmStatic
        @BeforeClass
        fun useTheMadeUpEntra() {
            val context = InstrumentationRegistry.getInstrumentation().targetContext
            startFacade(context).useTestMicrosoft(Harness.entraOrigin, Harness.entraCaPem)
        }
    }
}
