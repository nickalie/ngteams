package com.nickalie.ngteams.e2e

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.test.espresso.Espresso
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/** The chats load and the server answers on the emulator: a catch-up can take some seconds. */
private const val WRITE_MILLIS = 60_000L

/** The name of the group chat that New message makes. */
private const val NEW_TOPIC = "Made-up new group"

/**
 * The box of an open chat and the actions of a message, each write checked at the peer's client through the harness:
 * plain and formatted text, an @mention from the picker, a reply, a reaction set and taken back, an edit and a delete
 * of the user's own message, and New message to two people with a group name.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class ComposerE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun a_plainAndFormattedTextAndAMentionReachThePeer() {
        compose.openSamChat()
        compose.write("A made-up message from the box")
        compose.sendBox()
        Harness.peerDoes("seen A made-up message from the box")

        compose.onNodeWithTag("composer-format").performClick()
        compose.onNodeWithTag("format-bold").performClick()
        compose.write("Bold made-up words")
        compose.shot("composer-formatted")
        compose.sendBox()
        Harness.peerDoes("seen <strong>Bold made-up words</strong>")
        // closes the format bar; ComposerStateTest checks that a send leaves no mark for the next message
        compose.onNodeWithTag("composer-format").performClick()

        compose.write("Hello @Sa")
        compose.waitForTag("mention-candidate-0")
        compose.shot("composer-mention-picker")
        compose.onNodeWithTag("mention-candidate-0").performClick()
        compose.onNodeWithTag("composer-text").performTextInput("a made-up mention")
        compose.sendBox()
        Harness.peerDoes("seen-mention a made-up mention")
        compose.waitUntil(WRITE_MILLIS) { compose.inChat("a made-up mention", substring = true) }
    }

    @Test
    fun b_aReplyAndAReactionReachThePeer() {
        compose.openSamChat()
        Harness.peerDoes("send A made-up message to answer")
        compose.waitUntil(WRITE_MILLIS) { compose.inChat("A made-up message to answer") }

        compose.longPress("A made-up message to answer")
        compose.shot("message-sheet")
        compose.onNodeWithTag("pick-like").performClick()
        Harness.peerDoes("seen-reaction like")
        compose.waitForTag("reaction-like")
        compose.onNodeWithTag("chat-messages").performScrollToNode(hasAnyDescendant(hasTestTag("reaction-like")))
        compose.shot("message-reaction")
        compose.onNodeWithTag("reaction-like").performClick()
        Harness.peerDoes("seen-no-reaction like")

        compose.longPress("A made-up message to answer")
        compose.onNodeWithTag("sheet-more-reactions").performClick()
        compose.waitForTag("reaction-picker")
        compose.shot("reaction-picker")
        compose.onNodeWithTag("reaction-grid").performScrollToNode(hasTestTag("pick-heart"))
        compose.onNodeWithTag("pick-heart").performClick()
        Harness.peerDoes("seen-reaction heart")

        // the reply quotes the message's words, so it comes after the long presses that find them
        compose.longPress("A made-up message to answer")
        compose.onNodeWithTag("sheet-reply").performClick()
        compose.waitForTag("composer-replying")
        compose.write("A made-up reply")
        compose.shot("composer-replying")
        compose.sendBox()
        Harness.peerDoes("seen-reply A made-up reply")
    }

    @Test
    fun c_anEditAndADeleteOfTheUsersMessageReachThePeer() {
        compose.openSamChat()
        compose.waitUntil(WRITE_MILLIS) { compose.inChat("A made-up message from the box") }
        compose.longPress("A made-up message from the box")
        compose.onNodeWithTag("sheet-edit").performClick()
        compose.waitForTag("composer-editing")
        compose.onNodeWithTag("composer-text").performTextReplacement("A made-up message after the edit")
        compose.shot("composer-editing")
        compose.sendBox()
        Harness.peerDoes("seen-edited A made-up message after the edit")
        compose.waitUntil(WRITE_MILLIS) { compose.inChat("A made-up message after the edit") }

        compose.longPress("A made-up message after the edit")
        compose.onNodeWithTag("sheet-delete").performClick()
        compose.waitForTag("delete-dialog")
        compose.shot("message-delete")
        compose.onNodeWithTag("delete-confirm").performClick()
        Harness.peerDoes("seen-deleted")
        compose.waitUntil(WRITE_MILLIS) { !compose.inChat("A made-up message after the edit") }
    }

    @Test
    fun d_newMessageMakesAGroupChatWithItsFirstMessage() {
        compose.showAlexChats()
        compose.onNodeWithTag("new-chat").performClick()
        compose.waitForTag("new-chat-screen")
        compose.pickPerson("Sam")
        compose.pickPerson("Casey")
        compose.onNodeWithTag("new-chat-name-toggle").performClick()
        compose.onNodeWithTag("new-chat-name").performTextReplacement(NEW_TOPIC)
        compose.write("A made-up first message")
        compose.shot("new-chat")
        compose.sendBox()
        Harness.peerDoes("seen-chat $NEW_TOPIC|A made-up first message")
        compose.waitForTag("chat")
        compose.waitUntil(WRITE_MILLIS) { compose.inChat("A made-up first message") }
        Espresso.pressBack()
        compose.waitForTag("chat-list")
    }
}

/** Shows the accounts with Alex's chats loaded. */
internal fun ComposeTestRule.showAlexChats() {
    waitForTag("accounts")
    waitForShown("Alex Example")
    waitUntil(WRITE_MILLIS) { exists(hasClickAction() and hasAnyAncestor(hasTestTag("chat-rows"))) }
}

/** Opens Alex's 1:1 chat with Sam. */
internal fun ComposeTestRule.openSamChat() {
    showAlexChats()
    val row = hasClickAction() and hasAnyDescendant(hasText("Sam Example")) and hasAnyAncestor(hasTestTag("chat-rows"))
    waitUntil(WRITE_MILLIS) { exists(row) }
    onAllNodes(row, useUnmergedTree = true)[0].performClick()
    waitForTag("chat")
    waitForTag("composer-text")
}

/** Puts [text] in the box of the screen. */
internal fun ComposeTestRule.write(text: String) {
    onNodeWithTag("composer-text").performTextReplacement(text)
    waitForIdle()
}

internal fun ComposeTestRule.inChat(
    text: String,
    substring: Boolean = false,
) = exists(hasText(text, substring = substring) and hasAnyAncestor(hasTestTag("chat-messages")))

internal fun ComposeTestRule.exists(matcher: SemanticsMatcher) =
    onAllNodes(matcher, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()

/**
 * Sends what the box holds, and waits until the box empties: a problem that shows over the box instead fails the test
 * with its words.
 */
internal fun ComposeTestRule.sendBox() {
    onNodeWithTag("composer-send").performClick()
    waitUntil(WRITE_MILLIS) {
        val box =
            onAllNodes(hasTestTag("composer-text"))
                .fetchSemanticsNodes()
                .firstOrNull()
                ?.config
                ?.getOrNull(SemanticsProperties.EditableText)
        exists(hasTestTag("composer-problem")) || box?.text.isNullOrEmpty()
    }
    val problem =
        onAllNodes(hasTestTag("composer-problem"), useUnmergedTree = true)
            .fetchSemanticsNodes()
            .firstOrNull()
            ?.config
            ?.getOrNull(SemanticsProperties.Text)
            ?.joinToString { it.text }
    check(problem == null) { "the box did not send: $problem" }
}

/** Long-presses the bubble of the message that shows [text], and waits for its sheet. */
internal fun ComposeTestRule.longPress(text: String) {
    val shows = hasText(text, substring = true)
    onAllNodes(hasTestTag("message-body") and (shows or hasAnyDescendant(shows)), useUnmergedTree = true)[0]
        .performTouchInput { longClick() }
    waitForTag("message-sheet")
}

/** Types [name] in the "To:" box of New message, and takes the first person offered. */
internal fun ComposeTestRule.pickPerson(name: String) {
    onNodeWithTag("new-chat-to").performTextReplacement(name)
    waitUntil(WRITE_MILLIS) {
        exists(hasTestTag("new-chat-suggestion-0") and hasAnyDescendant(hasText(name, substring = true)))
    }
    onNodeWithTag("new-chat-suggestion-0").performClick()
    waitUntil(WRITE_MILLIS) { exists(hasAnyAncestor(hasTestTag("new-chat-person-0"))) }
}
