package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import com.github.takahirom.roborazzi.RobolectricDeviceQualifiers
import com.nickalie.ngteams.core.ffi.Mark
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.chats.ChatScreen
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.chats.NewChatScreen
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The box and a message's actions call the facade's writes with what the user did. */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = RobolectricDeviceQualifiers.Pixel7, sdk = [36])
class ComposerFlowTest {
    @get:Rule
    val compose = createComposeRule()

    private val view = FakeChatView("sam", writesPage())

    private fun chat() {
        val live = LiveAccount(FakeChatSource(views = mapOf("sam" to view)))
        compose.setContent { NgTeamsTheme(themes().first()) { ChatScreen(live, "sam", onBack = {}) } }
        waitFor("message-reactions")
    }

    private fun waitFor(tag: String) {
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag(tag)).fetchSemanticsNodes().isNotEmpty()
        }
    }

    private fun longPress(text: String) {
        compose
            .onAllNodes(hasTestTag("message-body") and hasText(text, substring = true))[0]
            .performTouchInput { longClick() }
        compose.waitForIdle()
    }

    private fun sendAndWait() {
        val before = view.sent.size
        compose.onNodeWithTag("composer-send").performClick()
        compose.waitUntil(timeoutMillis = 5_000) { view.sent.size > before }
    }

    @Test
    fun aFormattedDraftWithAMentionIsSentAndTheBoxEmpties() {
        chat()
        compose.onNodeWithTag("composer-format").performClick()
        compose.onNodeWithTag("format-bold").performClick()
        compose.onNodeWithTag("composer-text").performTextInput("Bold")
        compose.onNodeWithTag("format-bold").performClick()
        compose.onNodeWithTag("composer-text").performTextInput(" @Sa")
        waitFor("mention-candidate-0")
        compose.onNodeWithTag("mention-candidate-0").performClick()
        sendAndWait()
        val (draft, replyTo) = view.sent.last()
        assertEquals("Bold Sam Example ", draft.text)
        assertEquals(null, replyTo)
        assertEquals(Mark.BOLD, draft.marks.single().mark)
        assertEquals(0u, draft.marks.single().start)
        assertEquals(4u, draft.marks.single().end)
        assertEquals("8:orgid:sam", draft.mentions.single().mri)
        compose.waitUntil(timeoutMillis = 5_000) {
            compose
                .onAllNodes(hasText("Bold Sam Example", substring = true) and hasTestTag("composer-text"))
                .fetchSemanticsNodes()
                .isEmpty()
        }
    }

    private fun assertBoxHolds(text: String) {
        compose.onNode(hasTestTag("composer-text") and hasText(text)).assertIsDisplayed()
    }

    @Test
    fun theBoxEmptiesWhenTheSendStartsAndKeepsWhatIsTypedMeanwhile() {
        chat()
        val gate = CompletableDeferred<Unit>()
        view.gate = gate
        compose.onNodeWithTag("composer-text").performTextInput("A made-up first")
        compose.onNodeWithTag("composer-send").performClick()
        compose.waitUntil(timeoutMillis = 5_000) { view.calls.contains("send") }
        compose.onNodeWithTag("composer-text").performTextInput("more")
        assertBoxHolds("more")
        gate.complete(Unit)
        compose.waitUntil(timeoutMillis = 5_000) { view.sent.isNotEmpty() }
        assertEquals(
            "A made-up first",
            view.sent
                .single()
                .first.text,
        )
        compose.waitForIdle()
        assertBoxHolds("more")
    }

    @Test
    fun aRefusalShowsOverTheBoxAndKeepsTheDraft() {
        chat()
        view.refusal = MobileException.Refused("Type a message first.")
        compose.onNodeWithTag("composer-text").performTextInput("A made-up draft")
        compose.onNodeWithTag("composer-send").performClick()
        waitFor("composer-problem")
        compose.onNodeWithTag("composer-problem").assertIsDisplayed()
        compose
            .onNode(hasText("A made-up draft", substring = true) and hasTestTag("composer-text"))
            .assertIsDisplayed()
        assertTrue(view.calls.contains("send"))
    }

    @Test
    fun aReplyAnEditAndADeleteGoToTheirMessages() {
        chat()
        longPress("Hello")
        compose.onNodeWithTag("sheet-reply").performClick()
        waitFor("composer-replying")
        compose.onNodeWithTag("composer-text").performTextInput("A made-up reply")
        sendAndWait()
        assertEquals("1", view.sent.last().second)

        longPress("Thanks, I read it.")
        compose.onNodeWithTag("sheet-edit").performClick()
        waitFor("composer-editing")
        compose.onNodeWithTag("composer-text").performTextReplacement("Thanks, I read it twice.")
        sendAndWait()
        assertTrue(view.calls.contains("edit 4"))
        assertEquals(
            "Thanks, I read it twice.",
            view.sent
                .last()
                .first.text,
        )

        longPress("Thanks, I read it.")
        compose.onNodeWithTag("sheet-delete").performClick()
        compose.onNodeWithTag("delete-confirm").performClick()
        compose.waitUntil(timeoutMillis = 5_000) { view.calls.contains("delete 4") }
    }

    @Test
    fun aReactionFromTheSheetTheChipAndThePickerAndSendAgain() {
        chat()
        longPress("Hello")
        compose.onNodeWithTag("pick-heart").performClick()
        compose.waitUntil(timeoutMillis = 5_000) { view.calls.contains("react 1 heart") }
        compose.onNodeWithTag("reaction-like").performClick()
        compose.waitUntil(timeoutMillis = 5_000) { view.calls.contains("react 1 like") }
        longPress("Hello")
        compose.onNodeWithTag("sheet-more-reactions").performClick()
        waitFor("reaction-grid")
        compose.onNodeWithTag("message-send-again").performClick()
        compose.waitUntil(timeoutMillis = 5_000) { view.calls.contains("resend 7") }
    }

    @Test
    fun aBulletOnAnEmptyBoxHidesThePlaceholder() {
        chat()
        compose.onNodeWithText("Type a message").assertIsDisplayed()
        compose.onNodeWithTag("composer-format").performClick()
        compose.onNodeWithTag("format-bullets").performClick()
        compose.onNodeWithText("Type a message").assertDoesNotExist()
    }

    @Test
    fun newMessageStartsAChatWithThePeopleTheNameAndTheDraft() {
        val source = FakeChatSource()
        var opened: String? = null
        compose.setContent {
            NgTeamsTheme(themes().first()) {
                NewChatScreen(LiveAccount(source), onBack = {}, onStart = { opened = it })
            }
        }
        compose.onNodeWithTag("new-chat-to").performTextInput("Cleo")
        waitFor("new-chat-suggestion-0")
        compose.onNodeWithTag("new-chat-suggestion-0").performClick()
        compose.onNodeWithTag("new-chat-to").performTextInput("Dee")
        compose.waitUntil(timeoutMillis = 5_000) {
            compose
                .onAllNodes(hasTestTag("new-chat-suggestion-0") and hasText("Dee Example", substring = true))
                .fetchSemanticsNodes()
                .isNotEmpty()
        }
        compose.onNodeWithTag("new-chat-suggestion-0").performClick()
        compose.onNodeWithTag("new-chat-name-toggle").performClick()
        compose.onNodeWithTag("new-chat-name").performTextInput("Made-up group")
        compose.onNodeWithTag("composer-text").performTextInput("A made-up first message")
        compose.onNodeWithTag("composer-send").performClick()
        compose.waitUntil(timeoutMillis = 5_000) { opened != null }
        assertEquals("new-chat", opened)
        val (people, topic, draft) = source.started.single()
        assertEquals(listOf("8:orgid:cleo", "8:orgid:dee"), people)
        assertEquals("Made-up group", topic)
        assertEquals("A made-up first message", draft.text)
    }

    @Test
    fun newMessageKeepsTheDraftAndTakesNoSecondSendUntilTheChatIsMade() {
        val source = FakeChatSource()
        val gate = CompletableDeferred<Unit>()
        source.startGate = gate
        source.startFailure = MobileException.Refused("The chat couldn't be made.")
        compose.setContent {
            NgTeamsTheme(themes().first()) { NewChatScreen(LiveAccount(source), onBack = {}, onStart = {}) }
        }
        compose.onNodeWithTag("new-chat-to").performTextInput("Cleo")
        waitFor("new-chat-suggestion-0")
        compose.onNodeWithTag("new-chat-suggestion-0").performClick()
        compose.onNodeWithTag("composer-text").performTextInput("A made-up first message")
        compose.onNodeWithTag("composer-send").performClick()
        compose.waitUntil(timeoutMillis = 5_000) { source.started.isNotEmpty() }
        compose.onNodeWithTag("composer-send").assertIsNotEnabled()
        compose.onNodeWithTag("composer-format").performClick()
        for (tool in listOf("format-bold", "format-bullets", "format-quote", "format-link")) {
            compose.onNodeWithTag(tool).assertIsNotEnabled()
        }
        assertBoxHolds("A made-up first message")
        gate.complete(Unit)
        waitFor("composer-problem")
        assertBoxHolds("A made-up first message")
        assertEquals(1, source.started.size)
    }
}
