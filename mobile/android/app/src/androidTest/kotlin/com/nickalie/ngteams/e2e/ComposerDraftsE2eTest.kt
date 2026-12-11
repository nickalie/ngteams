package com.nickalie.ngteams.e2e

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.AndroidComposeTestRule
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.espresso.Espresso
import androidx.test.ext.junit.rules.ActivityScenarioRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/** How long a write may take to reach the server and come back. */
private const val WRITE_MILLIS = 60_000L

/** How long a kept draft may take to come back in the box. */
internal const val KEPT_MILLIS = 10_000L

/** How long a box must stay empty to show that no draft came back. */
private const val GONE_MILLIS = 3_000L

private const val TO_ANSWER = "A made-up message to answer over a rotation"
private const val DRAFT_REPLY = "A made-up bold reply over a rotation"
private const val TO_EDIT = "A made-up message to edit over a rotation"
private const val DRAFT_EDIT = "A made-up message after an edit over a rotation"
private const val DRAFT_SAM = "A made-up draft for Sam"
private const val DRAFT_CASEY = "A made-up draft for Casey"
private const val DRAFT_GONE = "A made-up draft of an account that goes"

/**
 * The drafts of the box, as a user meets them: a rotation and the back gesture keep the marks, the format bar, a reply
 * and an edit, and each still goes to its message after that; the drafts of two chats and of two accounts stay apart;
 * an account that the user removes takes its drafts with it. The last test signs Sam in again: Sam is then the last
 * account on the rail.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class ComposerDraftsE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun a_aRotationAndTheBackGestureKeepTheMarksTheFormatBarAndTheReply() {
        compose.openSamChat()
        Harness.peerDoes("send $TO_ANSWER")
        compose.waitUntil(WRITE_MILLIS) { compose.inChat(TO_ANSWER) }
        compose.longPress(TO_ANSWER)
        compose.onNodeWithTag("sheet-reply").performClick()
        compose.waitForTag("composer-replying")
        compose.onNodeWithTag("composer-format").performClick()
        compose.onNodeWithTag("format-bold").performClick()
        compose.write(DRAFT_REPLY)

        compose.activityRule.scenario.recreate()
        compose.waitForTag("composer-text")
        compose.keepsTheBoldReply("composer-reply-after-rotation")

        compose.closeChat()
        compose.openSamChat()
        compose.keepsTheBoldReply("composer-reply-after-back")

        compose.sendBox()
        Harness.peerDoes("seen-reply <strong>$DRAFT_REPLY</strong>")
    }

    @Test
    fun b_aRotationAndTheBackGestureKeepTheEdit() {
        compose.openSamChat()
        compose.write(TO_EDIT)
        compose.sendBox()
        Harness.peerDoes("seen $TO_EDIT")
        compose.waitUntil(WRITE_MILLIS) { compose.inChat(TO_EDIT) }
        compose.longPress(TO_EDIT)
        compose.onNodeWithTag("sheet-edit").performClick()
        compose.waitForTag("composer-editing")
        compose.write(DRAFT_EDIT)

        compose.activityRule.scenario.recreate()
        compose.waitForTag("composer-text")
        compose.keepsTheEdit("composer-edit-after-rotation")

        compose.closeChat()
        compose.openSamChat()
        compose.keepsTheEdit("composer-edit-after-back")

        compose.sendBox()
        Harness.peerDoes("seen-edited $DRAFT_EDIT")
        compose.waitUntil(WRITE_MILLIS) { compose.inChat(DRAFT_EDIT) }
    }

    @Test
    fun c_theDraftsOfTwoChatsStayApart() {
        compose.openSamChat()
        compose.write(DRAFT_SAM)
        compose.closeChat()
        compose.openChatOf("Casey Example")
        compose.stillEmpty("the box of Casey shows the draft of Sam")
        compose.write(DRAFT_CASEY)
        compose.closeChat()

        compose.openSamChat()
        compose.holds(DRAFT_SAM, "composer-draft-sam")
        compose.write("")
        compose.closeChat()
        compose.openChatOf("Casey Example")
        compose.holds(DRAFT_CASEY, "composer-draft-casey")
        compose.write("")
        compose.closeChat()
    }

    @Test
    fun d_aRemovedAccountTakesItsDrafts() {
        compose.showAlexChats()
        compose.onNodeWithTag("rail-account-1").performClick()
        compose.waitForShown("Sam Example")
        compose.signInAgainIfSignedOut()
        compose.openChatOf("Alex Example")
        compose.write(DRAFT_GONE)
        compose.closeChat()
        compose.openChatOf("Alex Example")
        compose.holds(DRAFT_GONE, "composer-draft-other-account")
        compose.closeChat()

        compose.onNodeWithTag("rail-account-0").performClick()
        compose.openSamChat()
        compose.stillEmpty("the box of Alex shows the draft of the account of Sam")
        compose.closeChat()

        val mobile = facade()
        val before = runBlocking { mobile.accounts() }.first { it.upn == Harness.peer }.id
        compose.onNodeWithTag("rail-account-1").performClick()
        compose.waitForShown("Sam Example")
        compose.onNodeWithTag("rail-status").performClick()
        compose.waitForTag("account-menu-remove")
        compose.onNodeWithTag("account-menu-remove").performClick()
        // the rail moves the accounts after Sam up, so the place of Sam does not show the removal
        compose.waitUntil(WRITE_MILLIS) { runBlocking { mobile.accounts() }.none { it.upn == Harness.peer } }
        compose.waitForShown("Alex Example")

        compose.onNodeWithTag("rail-add-account").performClick()
        compose.signIn(Harness.peer, "Sam Example")
        val after = runBlocking { mobile.accounts() }.first { it.upn == Harness.peer }.id
        assertEquals("the account of Sam has a new id after the new sign-in", before, after)
        compose.openChatOf("Alex Example")
        compose.stillEmpty("the box shows the draft of the removed account")
        compose.shot("composer-draft-after-removal")
        compose.closeChat()
        compose.onNodeWithTag("rail-account-0").performClick()
        compose.waitForShown("Alex Example")
    }
}

/** The text of the field with [tag]. */
internal fun ComposeTestRule.fieldText(tag: String): String? =
    onAllNodes(hasTestTag(tag))
        .fetchSemanticsNodes()
        .firstOrNull()
        ?.config
        ?.getOrNull(SemanticsProperties.EditableText)
        ?.text

/** Hides the keyboard, then closes the open chat with the back gesture. */
internal fun AndroidComposeTestRule<ActivityScenarioRule<MainActivity>, MainActivity>.closeChat() {
    activityRule.scenario.onActivity { activity ->
        WindowCompat.getInsetsController(activity.window, activity.window.decorView).hide(WindowInsetsCompat.Type.ime())
    }
    waitUntil(WRITE_MILLIS) { !keyboardShows() }
    Espresso.pressBack()
    waitForTag("chat-list")
}

/** Opens the chat of the shown account whose row shows [name]. */
internal fun ComposeTestRule.openChatOf(name: String) {
    val row = hasClickAction() and hasAnyDescendant(hasText(name)) and hasAnyAncestor(hasTestTag("chat-rows"))
    waitUntil(WRITE_MILLIS) { exists(row) }
    onAllNodes(row, useUnmergedTree = true)[0].performClick()
    waitForTag("chat")
    waitForTag("composer-text")
    waitUntil(WRITE_MILLIS) { title(name) }
}

/** Opens the format bar if it is closed. */
internal fun ComposeTestRule.showFormatBar() {
    if (!exists(hasTestTag("format-bar"))) onNodeWithTag("composer-format").performClick()
    waitForTag("format-bar")
}

/** Waits until the box holds [text], takes the shot [name], and fails with what the box holds if it never does. */
internal fun ComposeTestRule.holds(
    text: String,
    name: String,
) {
    val kept = runCatching { waitUntil(KEPT_MILLIS) { boxText() == text } }
    shot(name)
    check(kept.isSuccess) { "the box holds \"${boxText()}\", not \"$text\"" }
}

/** Checks that the box stays empty for a while: a kept draft shows at once when the chat opens. */
private fun ComposeTestRule.stillEmpty(why: String) {
    val shown = runCatching { waitUntil(GONE_MILLIS) { !boxText().isNullOrEmpty() } }.isSuccess
    check(!shown) { "$why: \"${boxText()}\"" }
}

private fun ComposeTestRule.keepsTheBoldReply(name: String) {
    holds(DRAFT_REPLY, name)
    check(exists(hasTestTag("composer-replying"))) { "the box lost its reply" }
    check(exists(hasTestTag("format-bar"))) { "the format bar closed" }
    onNodeWithTag("format-bold").assertIsOn()
}

private fun ComposeTestRule.keepsTheEdit(name: String) {
    holds(DRAFT_EDIT, name)
    check(exists(hasTestTag("composer-editing"))) { "the box lost its edit" }
}

private fun ComposeTestRule.signInAgainIfSignedOut() {
    if (!exists(hasTestTag("account-signed-out"))) return
    onNodeWithTag("account-sign-in").performClick()
    waitForText("Enter your password to sign in", substring = true)
    type("password", Harness.password)
    send()
    waitForTag("accounts")
    waitForNoTag("account-signed-out")
}
