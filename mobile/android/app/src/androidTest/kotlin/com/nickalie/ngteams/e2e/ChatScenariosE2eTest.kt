package com.nickalie.ngteams.e2e

import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performFirstLinkClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performScrollToNode
import androidx.test.espresso.Espresso
import androidx.test.espresso.intent.Intents
import androidx.test.espresso.intent.Intents.intended
import androidx.test.espresso.intent.Intents.intending
import androidx.test.espresso.intent.matcher.IntentMatchers.hasAction
import androidx.test.espresso.intent.matcher.IntentMatchers.hasData
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.hamcrest.Matchers.allOf
import org.junit.Assert.assertEquals
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/** The chats load and the server answers on the emulator: a catch-up can take some seconds. */
private const val CHAT_MILLIS = 60_000L

/** The link in the rich message of the harness. */
private const val LINK = "https://example.test/made-up-link"

/** The new name of the history chat. */
private const val RENAMED = "Made-up history, renamed"

/** How many group chats the harness makes for the long list: more than one screen of rows. */
private const val MADE_CHATS = 30

/**
 * More of the chats after [ChatsE2eTest], as a user reads them: each kind of rich text and a link that opens, an edit
 * and a delete of the peer, a rotation and the back gesture in an open chat, a long list that scrolls and a chat that
 * a new message moves up, the list of a second account, and a group chat that the peer renames, with its line in the
 * chat. A muted chat is not in the rail's unread count, and shows the crossed-out bell in its row and its header.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class ChatScenariosE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun a_eachKindOfRichTextShowsAndALinkOpens() {
        showAlexChats()
        Harness.peerDoes("rich")
        open("Sam Example")
        compose.waitUntil(CHAT_MILLIS) { inChat("Bold words", substring = true) }
        for (text in listOf("italic words", "inline_code()", "Alex Example", "🎉")) {
            check(inChat(text, substring = true)) { "the rich message does not show $text" }
        }
        for (text in listOf("A made-up quote", "First made-up item", "Second made-up item", "let made_up = 1;")) {
            check(inChat(text, substring = true)) { "the rich message does not show $text" }
        }
        check(exists(hasTestTag("rich-code"))) { "the block of code does not show as code" }
        compose.shot("chat-rich")

        Intents.init()
        try {
            intending(hasAction(Intent.ACTION_VIEW))
                .respondWith(android.app.Instrumentation.ActivityResult(android.app.Activity.RESULT_OK, null))
            compose
                .onAllNodes(hasText("a made-up link", substring = true) and inMessages(), useUnmergedTree = true)[0]
                .performFirstLinkClick()
            compose.waitForIdle()
            intended(allOf(hasAction(Intent.ACTION_VIEW), hasData(Uri.parse(LINK))))
        } finally {
            Intents.release()
        }
    }

    @Test
    fun b_anEditAndADeleteOfThePeerShowInTheOpenChat() {
        showAlexChats()
        open("Sam Example")
        // the first message comes after the "New messages" divider with a header; the next one continues its group
        Harness.peerDoes("send A made-up message before the edit")
        Harness.peerDoes("send A made-up message to edit")
        compose.waitUntil(CHAT_MILLIS) { inChat("A made-up message to edit") }
        Harness.peerDoes("edit The made-up message after the edit")
        compose.waitUntil(CHAT_MILLIS) { inChat("The made-up message after the edit") }
        // the edited message has no header: its mark is under its bubble
        check(
            exists(
                hasTestTag("message") and hasAnyDescendant(hasText("The made-up message after the edit")) and
                    hasAnyDescendant(hasTestTag("message-edited")) and
                    !hasAnyDescendant(hasTestTag("message-sender")),
            ),
        ) { "the edited message without a header shows no \"Edited\" mark under its bubble" }
        compose.shot("chat-edited")
        Harness.peerDoes("delete")
        compose.waitUntil(CHAT_MILLIS) { inChat("This message was deleted") }
        check(!inChat("The made-up message after the edit")) { "the deleted message still shows its text" }
        compose.shot("chat-deleted")
    }

    @Test
    fun c_aRotationKeepsTheOpenChatAndTheBackGestureClosesIt() {
        showAlexChats()
        open("Sam Example")
        compose.waitUntil(CHAT_MILLIS) { inChat("This message was deleted") }
        compose.activityRule.scenario.recreate()
        compose.waitForTag("chat")
        compose.waitUntil(CHAT_MILLIS) { inChat("This message was deleted") }
        check(exists(hasTestTag("chat-title") and hasText("Sam Example"))) {
            "the chat after the rotation is not the chat with Sam"
        }
        Espresso.pressBack()
        compose.waitForTag("chat-list")
        compose.waitForNoTag("chat")
    }

    @Test
    fun d_aLongListScrollsAndANewMessageMovesItsChatToTheTop() {
        showAlexChats()
        Harness.peerDoes("chats $MADE_CHATS")
        compose.waitUntil(CHAT_MILLIS) { rowOf("Made-up chat $MADE_CHATS") }
        compose.shot("chats-long")
        compose.onNodeWithTag("chat-rows").performScrollToNode(mergedRow("Sam Example"))
        compose.waitUntil(CHAT_MILLIS) { rowOf("Made-up chat 1") }
        compose.shot("chats-long-bottom")

        Harness.peerDoes("send A made-up message moves the chat up")
        compose.onNodeWithTag("chat-rows").performScrollToIndex(0)
        compose.waitUntil(CHAT_MILLIS) { firstRowShows("A made-up message moves the chat up") }
        check(firstRowShows("Sam Example")) { "the first row is not the chat with Sam" }
        compose.shot("chats-moved-up")
    }

    @Test
    fun e_aSecondAccountHasItsOwnListAndAMutedChatIsNotCounted() {
        showAlexChats()
        compose.onNodeWithTag("rail-account-1").performClick()
        compose.waitForShown("Sam Example")
        if (exists(hasTestTag("account-signed-out"))) {
            compose.onNodeWithTag("account-sign-in").performClick()
            compose.waitForText("Enter your password to sign in", substring = true)
            compose.type("password", Harness.password)
            compose.send()
            compose.waitForTag("accounts")
            compose.waitForNoTag("account-signed-out")
        }
        compose.waitUntil(CHAT_MILLIS) { rowOf("Alex Example") }
        check(!rowOf("Sam Example")) { "the list of Sam shows a chat named after Sam" }
        compose.shot("chats-second-account")

        // the chat with Sam is unread for Alex since the last test: the rail counts it, until it is muted
        compose.waitUntil(CHAT_MILLIS) { railCount(0) > 0 }
        val before = railCount(0)
        Harness.peerDoes("mute")
        compose.waitUntil(CHAT_MILLIS) { railCount(0) == before - 1 }
        Harness.peerDoes("send A made-up message to the muted chat")
        // the list of Alex shows the message, so the account of the count has it; the rail counts only another account
        compose.onNodeWithTag("rail-account-0").performClick()
        compose.waitForShown("Alex Example")
        compose.waitUntil(CHAT_MILLIS) { rowOf("A made-up message to the muted chat") }
        compose.onNodeWithTag("rail-account-1").performClick()
        compose.waitForShown("Sam Example")
        compose.waitUntil(CHAT_MILLIS) { rowOf("Alex Example") }
        assertEquals(before - 1, railCount(0))
        compose.shot("chats-muted-not-counted")

        compose.onNodeWithTag("rail-account-0").performClick()
        compose.waitForShown("Alex Example")
    }

    @Test
    fun ea_aMutedChatShowsItsBellInTheListAndTheHeader() {
        showAlexChats()
        // the last test muted the chat with Sam for Alex
        val bellInRow = hasTestTag("avatar-muted") and hasAnyAncestor(row("Sam Example"))
        compose.waitUntil(CHAT_MILLIS) { exists(bellInRow) }
        check(!exists(anyPresenceBadge() and hasAnyAncestor(row("Sam Example")))) {
            "the muted row shows a presence badge"
        }
        compose.shot("chats-muted-bell")
        open("Sam Example")
        val bellInHeader = hasTestTag("avatar-muted") and hasAnyAncestor(hasTestTag("chat-header"))
        compose.waitUntil(CHAT_MILLIS) { exists(bellInHeader) }
        compose.shot("chat-muted-bell")
        Espresso.pressBack()
        compose.waitForTag("chat-list")
    }

    @Test
    fun f_aRenameOfTheGroupChatShowsInTheListTheHeaderAndTheChat() {
        showAlexChats()
        Harness.peerDoes("rename $RENAMED")
        val deadline = SystemClock.uptimeMillis() + CHAT_MILLIS
        while (!scrolledTo(mergedRow(RENAMED))) {
            if (SystemClock.uptimeMillis() > deadline) {
                compose.onNodeWithTag("chat-rows").performScrollToNode(mergedRow("Made-up history"))
                compose.shot("chats-rename-missing")
                error("the list does not show the new name of the history chat")
            }
            SystemClock.sleep(SETTLE_MS)
        }
        open(RENAMED)
        compose.waitUntil(CHAT_MILLIS) { inChat("History message 229") }
        check(exists(hasTestTag("chat-title") and hasText(RENAMED))) { "the header does not show the new name" }
        val renamedLine = "Sam Example changed the group name to $RENAMED."
        compose.waitUntil(CHAT_MILLIS) { exists(hasTestTag("chat-event") and hasText(renamedLine, substring = true)) }
        compose.shot("chat-renamed")
    }

    private fun showAlexChats() {
        compose.waitForTag("accounts")
        compose.waitForShown("Alex Example")
        compose.waitUntil(CHAT_MILLIS) { exists(hasClickAction() and hasAnyAncestor(hasTestTag("chat-rows"))) }
    }

    /** Whether the list scrolls to a node that [matcher] finds. */
    private fun scrolledTo(matcher: SemanticsMatcher) =
        runCatching { compose.onNodeWithTag("chat-rows").performScrollToNode(matcher) }.isSuccess

    /** A row that shows [text], in the merged tree: a row merges its texts into itself. */
    private fun mergedRow(text: String) = hasClickAction() and hasText(text, substring = true)

    /** A row of the chat list that shows [text]. */
    private fun row(text: String) =
        hasClickAction() and hasAnyDescendant(hasText(text, substring = true)) and
            hasAnyAncestor(hasTestTag("chat-rows"))

    private fun rowOf(text: String) = exists(row(text))

    private fun anyPresenceBadge() =
        SemanticsMatcher("has a presence badge tag") {
            it.config.getOrNull(SemanticsProperties.TestTag)?.startsWith("presence-") == true
        }

    private fun inMessages() = hasAnyAncestor(hasTestTag("chat-messages"))

    private fun inChat(
        text: String,
        substring: Boolean = false,
    ) = exists(hasText(text, substring = substring) and inMessages())

    private fun exists(matcher: SemanticsMatcher) =
        compose.onAllNodes(matcher, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()

    private fun open(text: String) {
        compose.onAllNodes(row(text), useUnmergedTree = true)[0].performClick()
        compose.waitForTag("chat")
    }

    /** Whether the top row of the list shows [text]. */
    private fun firstRowShows(text: String): Boolean {
        val rows =
            compose
                .onAllNodes(hasClickAction() and hasAnyAncestor(hasTestTag("chat-rows")), useUnmergedTree = true)
                .fetchSemanticsNodes()
        val top = rows.minByOrNull { it.boundsInRoot.top } ?: return false
        return compose
            .onAllNodes(hasText(text, substring = true), useUnmergedTree = true)
            .fetchSemanticsNodes()
            .any { node -> generateSequence(node.parent) { it.parent }.any { it.id == top.id } }
    }

    /** The unread count on the rail for the account at [index], 0 if it shows none. */
    private fun railCount(index: Int): Int =
        compose
            .onAllNodes(hasAnyAncestor(hasTestTag("rail-unread-$index")), useUnmergedTree = true)
            .fetchSemanticsNodes()
            .firstNotNullOfOrNull { node ->
                node.config
                    .getOrNull(SemanticsProperties.Text)
                    ?.firstOrNull()
                    ?.text
            }?.toIntOrNull() ?: 0
}

/** How long the test waits for a count that must not change. */
private const val SETTLE_MS = 3_000L
