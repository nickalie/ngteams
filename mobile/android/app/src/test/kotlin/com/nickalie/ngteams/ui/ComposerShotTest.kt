package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.RobolectricDeviceQualifiers
import com.github.takahirom.roborazzi.captureRoboImage
import com.github.takahirom.roborazzi.captureScreenRoboImage
import com.nickalie.ngteams.DESKTOP_THEME_KEYS
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.chats.ChatScreen
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.chats.NewChatScreen
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * The writes of an open chat in each theme of the desktop: a formatted draft with the format bar, a draft with a list
 * and a quote, the @mention picker, a reply and an edit in the box, reactions and a failed post under their messages,
 * a message's sheet, every reaction, the question before a delete, and New message.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = RobolectricDeviceQualifiers.Pixel7, sdk = [36])
@OptIn(ExperimentalRoborazziApi::class)
class ComposerShotTest(
    private val key: String,
) {
    @get:Rule
    val compose = createComposeRule()

    private fun chat() {
        val theme = themes().first { it.key == key }
        val view = FakeChatView("sam", writesPage())
        val live = LiveAccount(FakeChatSource(views = mapOf("sam" to view)))
        compose.setContent { NgTeamsTheme(theme) { ChatScreen(live, "sam", onBack = {}) } }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("message-reactions")).fetchSemanticsNodes().isNotEmpty()
        }
    }

    private fun longPress(text: String) {
        compose
            .onAllNodes(hasTestTag("message-body") and hasText(text, substring = true))[0]
            .performTouchInput { longClick() }
        compose.waitForIdle()
    }

    @Test
    fun formatted() {
        chat()
        compose.onNodeWithTag("composer-format").performClick()
        compose.onNodeWithTag("format-bold").performClick()
        compose.onNodeWithTag("composer-text").performTextInput("A made-up bold draft")
        compose.onNodeWithTag("format-bar").assertIsDisplayed()
        compose.onNodeWithTag("message-send-again").assertIsDisplayed()
        compose.onNodeWithTag("chat").captureRoboImage("src/test/screenshots/composer-formatted_$key.png")
    }

    @Test
    fun lists() {
        chat()
        compose.onNodeWithTag("composer-format").performClick()
        compose.onNodeWithTag("composer-text").performTextInput("A made-up plan")
        compose.onNodeWithTag("format-bullets").performClick()
        compose.onNodeWithTag("composer-text").performTextInput("\nthe second step")
        compose.onNodeWithTag("composer-text").performTextInput("\n")
        compose.onNodeWithTag("composer-text").performTextInput("\n")
        compose.onNodeWithTag("format-quote").performClick()
        compose.onNodeWithTag("composer-text").performTextInput("as it was said")
        compose.onNodeWithTag("format-quote").assertIsDisplayed()
        compose.onNodeWithTag("chat").captureRoboImage("src/test/screenshots/composer-lists_$key.png")
    }

    @Test
    fun mentionPicker() {
        chat()
        compose.onNodeWithTag("composer-text").performTextReplacement("Hello @")
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("mention-candidate-1")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("chat").captureRoboImage("src/test/screenshots/composer-mention_$key.png")
    }

    @Test
    fun replying() {
        chat()
        longPress("Hello")
        compose.onNodeWithTag("sheet-reply").performClick()
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("composer-replying")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("chat").captureRoboImage("src/test/screenshots/composer-reply_$key.png")
    }

    @Test
    fun editing() {
        chat()
        longPress("Thanks, I read it.")
        compose.onNodeWithTag("sheet-edit").performClick()
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("composer-editing")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("chat").captureRoboImage("src/test/screenshots/composer-edit_$key.png")
    }

    @Test
    fun sheet() {
        chat()
        longPress("Thanks, I read it.")
        compose.onNodeWithTag("sheet-delete").assertIsDisplayed()
        captureScreenRoboImage("src/test/screenshots/message-sheet_$key.png")
    }

    @Test
    fun picker() {
        chat()
        longPress("Hello")
        compose.onNodeWithTag("sheet-more-reactions").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("reaction-grid").assertIsDisplayed()
        captureScreenRoboImage("src/test/screenshots/reaction-picker_$key.png")
    }

    @Test
    fun deleteQuestion() {
        chat()
        longPress("Thanks, I read it.")
        compose.onNodeWithTag("sheet-delete").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("delete-confirm").assertIsDisplayed()
        captureScreenRoboImage("src/test/screenshots/message-delete_$key.png")
    }

    @Test
    fun newChat() {
        val theme = themes().first { it.key == key }
        val live = LiveAccount(FakeChatSource())
        compose.setContent { NgTeamsTheme(theme) { NewChatScreen(live, onBack = {}, onStart = {}) } }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("new-chat-suggestion-0")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("new-chat-suggestion-0").performClick()
        compose.onNodeWithTag("new-chat-name-toggle").performClick()
        compose.onNodeWithTag("new-chat-name").performTextReplacement("Made-up group")
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("new-chat-starting")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("new-chat-screen").captureRoboImage("src/test/screenshots/new-chat_$key.png")
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun keys(): List<Array<Any>> = DESKTOP_THEME_KEYS.map { arrayOf(it) }
    }
}
