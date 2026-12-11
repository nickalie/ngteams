package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import com.github.takahirom.roborazzi.RobolectricDeviceQualifiers
import com.github.takahirom.roborazzi.captureRoboImage
import com.nickalie.ngteams.DESKTOP_THEME_KEYS
import com.nickalie.ngteams.core.ffi.Change
import com.nickalie.ngteams.core.ffi.ChatList
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.accounts.AccountActions
import com.nickalie.ngteams.ui.accounts.AccountsScreen
import com.nickalie.ngteams.ui.chats.ChatScreen
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * The chats in each theme of the desktop: the chat list beside the rail (favourites, each kind of row, presence,
 * unread counts, another account's unread badge), the list with no chat, an open chat with each kind of item and
 * block, its picture loaded, and the header of a muted chat with its bell.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = RobolectricDeviceQualifiers.Pixel7, sdk = [36])
class ChatsShotTest(
    private val key: String,
) {
    @get:Rule
    val compose = createComposeRule()

    private val alex = account("alex@example.test", "Alex Example")
    private val sam = account("sam@example.test", "Sam Example")

    private fun list(
        chats: ChatList,
        failed: Boolean = false,
    ) {
        val theme = themes().first { it.key == key }
        val shown = LiveAccount(FakeChatSource(chats))
        if (failed) shown.changed(listOf(Change.CatchUpFailed))
        val other = LiveAccount(FakeChatSource()).apply { unreadChats = 3 }
        compose.setContent {
            NgTeamsTheme(theme) {
                AccountsScreen(
                    accounts = listOf(alex, sam),
                    shown = alex,
                    end = null,
                    signedOut = { false },
                    actions = AccountActions({}, {}, {}, {}, {}),
                    live = { id -> if (id == alex.id) shown else other },
                )
            }
        }
        compose.waitForIdle()
    }

    @Test
    fun chatList() {
        list(sampleList())
        compose.onNodeWithTag("chat-row-0").assertIsDisplayed()
        compose.onNodeWithTag("rail-unread-1").assertIsDisplayed()
        compose.onNodeWithTag("accounts").captureRoboImage("src/test/screenshots/chats_$key.png")
    }

    @Test
    fun emptyChatList() {
        list(ChatList(emptyList(), emptyList(), 0u))
        compose.onNodeWithTag("chat-list-empty").assertIsDisplayed()
        compose.onNodeWithTag("accounts").captureRoboImage("src/test/screenshots/chats-empty_$key.png")
    }

    @Test
    fun failedChatList() {
        list(ChatList(emptyList(), emptyList(), 0u), failed = true)
        compose.onNodeWithTag("chat-list-failed").assertIsDisplayed()
        compose.onNodeWithTag("accounts").captureRoboImage("src/test/screenshots/chats-failed_$key.png")
    }

    @Test
    fun chat() {
        val theme = themes().first { it.key == key }
        val live = LiveAccount(FakeChatSource())
        compose.setContent { NgTeamsTheme(theme) { ChatScreen(live, "sam", onBack = {}) } }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose
                .onAllNodes(
                    androidx.compose.ui.test
                        .hasTestTag("rich-picture"),
                    useUnmergedTree = true,
                ).fetchSemanticsNodes()
                .isNotEmpty()
        }
        compose.onNodeWithTag("chat-title").assertIsDisplayed()
        compose.onNodeWithTag("chat").captureRoboImage("src/test/screenshots/chat_$key.png")
    }

    @Test
    fun mutedChatHeader() {
        val theme = themes().first { it.key == key }
        val page = samplePage()
        val view = FakeChatView("sam", page.copy(header = page.header.copy(muted = true)))
        val live = LiveAccount(FakeChatSource(views = mapOf("sam" to view)))
        compose.setContent { NgTeamsTheme(theme) { ChatScreen(live, "sam", onBack = {}) } }
        compose.waitForIdle()
        compose.onNodeWithTag("avatar-muted", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithTag("chat-header").captureRoboImage("src/test/screenshots/chat-header-muted_$key.png")
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun keys(): List<Array<Any>> = DESKTOP_THEME_KEYS.map { arrayOf(it) }
    }
}
