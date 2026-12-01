package com.nickalie.ngteams.e2e

import android.os.SystemClock
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The chats load and the server answers on the emulator: a catch-up or an older page can take some seconds. */
private const val CHAT_MILLIS = 60_000L

/**
 * The chats of the user after [LostKeyE2eTest], against the own server of the harness: the chat list shows the 1:1
 * chat with the peer, unread; a message of the peer comes live into the list and into the open chat; the chat opened
 * clears its unread count; a picture of the peer shows through the engine's download path; the peer's typing shows;
 * and the group chat with more than a page of messages loads its older history up to its beginning.
 */
@RunWith(AndroidJUnit4::class)
class ChatsE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun aMessageOfThePeerShowsLiveAndTheChatReadsItsUnreadPictureAndTyping() {
        compose.waitForTag("accounts")
        compose.waitForShown("Alex Example")
        compose.waitUntil(CHAT_MILLIS) { rowOf("Sam Example") }
        compose.shot("chats-list")

        Harness.peerDoes("send A live made-up message")
        compose.waitUntil(CHAT_MILLIS) { rowOf("A live made-up message") }
        compose.waitUntil(CHAT_MILLIS) { exists(hasTestTag("chat-unread") and hasAnyAncestor(row("Sam Example"))) }
        compose.shot("chats-live")

        open("Sam Example")
        compose.waitForTag("chat")
        compose.waitUntil(CHAT_MILLIS) { inChat("A live made-up message") }
        Harness.peerDoes("send A second live message")
        compose.waitUntil(CHAT_MILLIS) { inChat("A second live message") }
        Harness.peerDoes("picture A made-up picture:")
        compose.waitUntil(CHAT_MILLIS) { exists(hasTestTag("rich-picture")) }
        Harness.peerDoes("type")
        compose.waitForText("Sam Example is typing…")
        compose.shot("chat-open")
        // the receipt goes once the chat has shown its newest message for a second, as on the desktop; the test's main
        // clock drives the app's delays, so the pause moves it
        compose.mainClock.advanceTimeBy(READ_PAUSE_MS)
        compose.waitForIdle()
        SystemClock.sleep(READ_PAUSE_MS)

        compose.onNodeWithTag("chat-back").performClick()
        compose.waitForTag("chat-list")
        compose.waitUntil(CHAT_MILLIS) {
            rowOf("Sam Example") && !exists(hasTestTag("chat-unread") and hasAnyAncestor(row("Sam Example")))
        }
        compose.shot("chats-read")
    }

    @Test
    fun theHistoryChatLoadsOlderMessagesUpToItsBeginning() {
        compose.waitForTag("accounts")
        compose.waitForShown("Alex Example")
        compose.waitUntil(CHAT_MILLIS) { rowOf(Harness.historyTopic) }
        open(Harness.historyTopic)
        compose.waitForTag("chat")
        compose.waitUntil(CHAT_MILLIS) { inChat("History message 229") }
        scrollToBeginning()
        compose.onNodeWithTag("chat-messages").performScrollToIndex(0)
        compose.waitUntil(CHAT_MILLIS) { inChat("History message 0") }
        compose.shot("chat-history-beginning")
    }

    /** A row of the chat list that shows [text]. */
    private fun row(text: String) =
        hasClickAction() and hasAnyDescendant(hasText(text)) and hasAnyAncestor(hasTestTag("chat-rows"))

    private fun rowOf(text: String) = exists(row(text))

    private fun inChat(text: String) = exists(hasText(text) and hasAnyAncestor(hasTestTag("chat-messages")))

    private fun exists(matcher: SemanticsMatcher) =
        compose.onAllNodes(matcher, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()

    private fun open(text: String) {
        compose.onAllNodes(row(text), useUnmergedTree = true)[0].performClick()
    }

    /** Scrolls the chat to its top until the top says that it is the chat's beginning. */
    private fun scrollToBeginning() {
        val deadline = SystemClock.uptimeMillis() + CHAT_MILLIS
        while (!exists(hasTestTag("chat-top-beginning"))) {
            check(SystemClock.uptimeMillis() < deadline) { "the beginning of the chat did not load" }
            compose.onNodeWithTag("chat-messages").performScrollToIndex(0)
            compose.waitForIdle()
            SystemClock.sleep(SCROLL_PAUSE_MS)
        }
    }
}

/** How long the user looks at the open chat before "Back". */
private const val READ_PAUSE_MS = 3_000L

/** How long the scroll to the top waits for an older page. */
private const val SCROLL_PAUSE_MS = 500L
