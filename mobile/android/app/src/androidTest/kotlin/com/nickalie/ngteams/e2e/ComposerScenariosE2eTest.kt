package com.nickalie.ngteams.e2e

import android.os.ParcelFileDescriptor
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.AndroidComposeTestRule
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextReplacement
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.espresso.Espresso
import androidx.test.ext.junit.rules.ActivityScenarioRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.nickalie.ngteams.MainActivity
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/** How long a write may take to reach the server and come back. */
private const val SCENARIO_MILLIS = 60_000L

/** How soon a sent message must show in the chat: before the server answers. */
private const val AT_ONCE_MILLIS = 3_000L

/** The message that the box sends while the gate is closed. */
private const val OFFLINE = "A made-up message while the gate is closed"

/** How long a draft may take to come back in the box. */
private const val DRAFT_MILLIS = 10_000L

private const val DRAFT_ROTATION = "A made-up draft before the rotation"

private const val DRAFT_BACK = "A made-up draft before the back gesture"

/** The first emoji of the picker, and its key. */
private const val GRIN = "\uD83D\uDE03"
private const val GRIN_KEY = "1f603_grinningfacewithbigeyes"

/** The last message of the 1:1 chat with Sam when the keyboard test starts. */
private const val NEWEST = "A made-up message at the end of the chat"

/**
 * The parts of the box and of a message's actions that [ComposerE2eTest] does not do, each as a user does them: more
 * marks, a link and an emoji; no Edit or Delete on the peer's message; reaction chips that count each person and show a
 * skin tone; New message to one person; a message sent while the network is down that goes once when it comes back;
 * the keyboard, a rotation and the back gesture with a draft in the box; the lists, the quote, Insert link and the
 * emoji picker.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class ComposerScenariosE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun a_italicCodeALinkAndAnEmojiReachThePeerAndShowAtOnce() {
        compose.openSamChat()
        compose.write("A made-up message that shows at once")
        compose.sendBox()
        compose.waitUntil(AT_ONCE_MILLIS) { compose.inChat("A made-up message that shows at once") }
        Harness.peerDoes("seen A made-up message that shows at once")

        compose.onNodeWithTag("composer-format").performClick()
        compose.onNodeWithTag("format-italic").performClick()
        compose.write("Italic made-up words")
        compose.sendBox()
        Harness.peerDoes("seen <i>Italic made-up words</i>")
        compose.onNodeWithTag("format-code").performClick()
        compose.write("made_up_code")
        compose.shot("composer-code")
        compose.sendBox()
        Harness.peerDoes("seen <code>made_up_code</code>")
        compose.onNodeWithTag("composer-format").performClick()

        compose.write("A made-up link https://example.com/made-up")
        compose.sendBox()
        Harness.peerDoes("seen <a href=\"https://example.com/made-up\"")
        compose.write("A made-up smile 😀")
        compose.sendBox()
        Harness.peerDoes("seen A made-up smile 😀")
        compose.waitUntil(SCENARIO_MILLIS) { compose.inChat("A made-up smile 😀") }
        compose.shot("composer-sent-marks")
    }

    @Test
    fun b_theSheetOfThePeersMessageHasNoEditAndNoDelete() {
        compose.openSamChat()
        Harness.peerDoes("send A made-up message of the peer")
        compose.waitUntil(SCENARIO_MILLIS) { compose.inChat("A made-up message of the peer") }
        compose.longPress("A made-up message of the peer")
        compose.shot("message-sheet-peer")
        check(compose.exists(hasTestTag("sheet-reply"))) { "the sheet of the peer's message has no Reply" }
        check(!compose.exists(hasTestTag("sheet-edit"))) { "the sheet of the peer's message has Edit" }
        check(!compose.exists(hasTestTag("sheet-delete"))) { "the sheet of the peer's message has Delete" }
    }

    @Test
    fun c_aChipCountsEachPersonAndShowsASkinTone() {
        compose.openSamChat()
        Harness.peerDoes("send A made-up message to react on")
        compose.waitUntil(SCENARIO_MILLIS) { compose.inChat("A made-up message to react on") }
        Harness.peerDoes("seen A made-up message to react on")

        compose.longPress("A made-up message to react on")
        compose.onNodeWithTag("pick-like").performClick()
        Harness.peerDoes("seen-reaction like")
        Harness.peerDoes("react like")
        Harness.peerDoes("react yes-tone3")
        compose.waitUntil(SCENARIO_MILLIS) { compose.chip("like", "2") && compose.chip("yes-tone3", "1") }
        compose.onNodeWithTag("chat-messages").performScrollToNode(hasAnyDescendant(hasTestTag("reaction-yes-tone3")))
        compose.shot("reaction-chips-counted")

        compose.onNodeWithTag("reaction-like").performClick()
        Harness.peerDoes("seen-no-reaction like")
        compose.waitUntil(SCENARIO_MILLIS) { compose.chip("like", "1") }
    }

    @Test
    fun d_newMessageToOnePersonOpensTheirChat() {
        compose.showAlexChats()
        compose.onNodeWithTag("new-chat").performClick()
        compose.waitForTag("new-chat-screen")
        compose.pickPerson("Casey")
        compose.write("A made-up first message to Casey")
        compose.shot("new-chat-one-person")
        compose.sendBox()
        Harness.peerDoes("seen-own A made-up first message to Casey")
        compose.waitForTag("chat")
        compose.waitUntil(SCENARIO_MILLIS) { compose.title("Casey Example") }
        compose.waitUntil(SCENARIO_MILLIS) { compose.inChat("A made-up first message to Casey") }
        Espresso.pressBack()
        compose.waitForTag("chat-list")

        compose.onNodeWithTag("new-chat").performClick()
        compose.waitForTag("new-chat-screen")
        compose.pickPerson("Sam")
        compose.write("A made-up message from New message to Sam")
        compose.sendBox()
        Harness.peerDoes("seen A made-up message from New message to Sam")
        compose.waitForTag("chat")
        compose.waitUntil(SCENARIO_MILLIS) { compose.title("Sam Example") }
        compose.waitUntil(SCENARIO_MILLIS) { compose.inChat("A made-up message to react on") }
    }

    @Test
    fun e_aMessageSentOfflineGoesOnceWhenTheNetworkComesBack() {
        compose.openSamChat()
        Harness.peerDoes("block")
        try {
            compose.write(OFFLINE)
            compose.onNodeWithTag("composer-send").performClick()
            compose.waitUntil(AT_ONCE_MILLIS) { compose.inChat(OFFLINE) }
            compose.waitUntil(SCENARIO_MILLIS) { compose.exists(hasTestTag("message-note")) }
            compose.shot("composer-offline")
        } finally {
            Harness.peerDoes("unblock")
        }
        Harness.peerDoes("seen-once $OFFLINE")
        compose.waitUntil(SCENARIO_MILLIS) { !compose.exists(hasTestTag("message-note")) }
        compose.shot("composer-online-again")
    }

    @Test
    fun f_theKeyboardKeepsTheEndOfTheList() {
        compose.openSamChat()
        compose.write(NEWEST)
        compose.sendBox()
        Harness.peerDoes("seen $NEWEST")
        compose.waitUntil(SCENARIO_MILLIS) { compose.inChat(NEWEST) }
        // the AVD has a hardware keyboard, which hides the on-screen keyboard unless this setting is on
        shell("settings put secure show_ime_with_hard_keyboard 1")
        try {
            compose.onNodeWithTag("composer-text").performClick()
            compose.waitUntil(SCENARIO_MILLIS) { compose.keyboardShows() }
            compose.waitForIdle()
            compose.shot("composer-keyboard")
            compose.onNode(hasText(NEWEST) and hasAnyAncestor(hasTestTag("chat-messages")), true).assertIsDisplayed()
        } finally {
            shell("settings put secure show_ime_with_hard_keyboard 0")
        }
    }

    @Test
    fun g_aRotationKeepsTheDraft() {
        compose.openSamChat()
        compose.write(DRAFT_ROTATION)
        compose.activityRule.scenario.recreate()
        compose.waitForTag("composer-text")
        compose.waitUntil(SCENARIO_MILLIS) { compose.inChat(NEWEST) }
        val kept = runCatching { compose.waitUntil(DRAFT_MILLIS) { compose.boxText() == DRAFT_ROTATION } }
        compose.shot("composer-draft-after-rotation")
        check(kept.isSuccess) { "the box after the rotation holds \"${compose.boxText()}\"" }
    }

    @Test
    fun h_theBackGestureKeepsTheDraft() {
        compose.openSamChat()
        compose.write(DRAFT_BACK)
        // the first back gesture closes the keyboard, as on a phone
        Espresso.closeSoftKeyboard()
        Espresso.pressBack()
        compose.waitForTag("chat-list")
        compose.openSamChat()
        val kept = runCatching { compose.waitUntil(DRAFT_MILLIS) { compose.boxText() == DRAFT_BACK } }
        compose.shot("composer-draft-after-back")
        check(kept.isSuccess) { "the box after the back gesture holds \"${compose.boxText()}\"" }
        compose.write("")
    }

    @Test
    fun i_listsAQuoteALinkAndAnEmojiFromThePickerReachThePeer() {
        compose.openSamChat()
        compose.onNodeWithTag("composer-format").performClick()
        compose.onNodeWithTag("format-bullets").performClick()
        compose.write("A made-up first point\nA made-up second point")
        compose.shot("composer-bullets")
        compose.sendBox()
        Harness.peerDoes("seen <ul><li>A made-up first point</li><li>A made-up second point</li></ul>")

        compose.onNodeWithTag("format-numbers").performClick()
        compose.write("A made-up first step\nA made-up second step")
        compose.shot("composer-numbers")
        compose.sendBox()
        Harness.peerDoes("seen <ol><li>A made-up first step</li><li>A made-up second step</li></ol>")

        compose.onNodeWithTag("format-quote").performClick()
        compose.write("A made-up quoted line")
        compose.shot("composer-quote")
        compose.sendBox()
        Harness.peerDoes("seen <blockquote><p>A made-up quoted line</p></blockquote>")

        compose.write("Read ")
        compose.onNodeWithTag("format-link").performClick()
        compose.waitForTag("link-dialog")
        compose.onNodeWithTag("link-text").performTextReplacement("the made-up plan")
        compose.onNodeWithTag("link-address").performTextReplacement("example.com/made-up-plan")
        compose.shot("composer-link-dialog")
        compose.onNodeWithTag("link-insert").performClick()
        compose.waitUntil(DRAFT_MILLIS) { compose.boxText() == "Read the made-up plan" }
        compose.shot("composer-link")
        compose.sendBox()
        Harness.peerDoes("seen <a href=\"https://example.com/made-up-plan\"")
        Harness.peerDoes("seen >the made-up plan</a>")
        compose.onNodeWithTag("composer-format").performClick()

        compose.write("A made-up grin ")
        compose.onNodeWithTag("composer-emoji").performClick()
        compose.waitForTag("emoji-picker")
        compose.shot("composer-emoji-picker")
        compose.onNodeWithTag("pick-$GRIN_KEY").performClick()
        compose.waitUntil(DRAFT_MILLIS) { compose.boxText() == "A made-up grin $GRIN" }
        compose.shot("composer-emoji")
        compose.sendBox()
        Harness.peerDoes("seen A made-up grin $GRIN")
        compose.waitUntil(SCENARIO_MILLIS) { compose.inChat("A made-up grin $GRIN") }
        compose.shot("composer-sent-tools")
    }
}

// reads the output to its end: a close at once can stop the command before it runs
internal fun shell(command: String) {
    val output =
        InstrumentationRegistry
            .getInstrumentation()
            .uiAutomation
            .executeShellCommand(command)
    ParcelFileDescriptor.AutoCloseInputStream(output).use { it.readBytes() }
}

private fun ComposeTestRule.chip(
    key: String,
    count: String,
) = exists(hasTestTag("reaction-$key") and hasAnyDescendant(hasText(count)))

internal fun ComposeTestRule.title(name: String) = exists(hasTestTag("chat-title") and hasText(name, substring = true))

internal fun ComposeTestRule.boxText(): String? =
    onAllNodes(hasTestTag("composer-text"))
        .fetchSemanticsNodes()
        .firstOrNull()
        ?.config
        ?.getOrNull(SemanticsProperties.EditableText)
        ?.text

internal fun AndroidComposeTestRule<ActivityScenarioRule<MainActivity>, MainActivity>.keyboardShows(): Boolean {
    var shows = false
    activityRule.scenario.onActivity { activity ->
        val insets = ViewCompat.getRootWindowInsets(activity.window.decorView)
        shows = insets?.isVisible(WindowInsetsCompat.Type.ime()) == true
    }
    return shows
}
