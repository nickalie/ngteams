package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import com.nickalie.ngteams.Accounts
import com.nickalie.ngteams.core.ffi.Change
import com.nickalie.ngteams.core.ffi.ChatItem
import com.nickalie.ngteams.core.ffi.ChatList
import com.nickalie.ngteams.core.ffi.ConnectionState
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.Older
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.chats.ChatScreen
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.chats.TYPING_TIMEOUT_MS
import com.nickalie.ngteams.ui.chats.countText
import com.nickalie.ngteams.ui.signin.CaChoice
import com.nickalie.ngteams.ui.theme.LIGHT_KEY
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * The chats of a running account: the list in the pane, a chat that opens over it and closes with "Back", a change
 * that reads the list and the chat again, the read receipt, older messages, the typing line and the rail's badge.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class ChatsFlowTest {
    @get:Rule
    val compose = createComposeRule()

    private val alex = account("alex@example.test", "Alex Example")
    private val sam = account("sam@example.test", "Sam Example")
    private val theme = themes().first { it.key == LIGHT_KEY }

    private fun accounts(set: FakeAccountSet) {
        compose.setContent {
            NgTeamsTheme(theme) { Accounts(set, FakeSignIns(), keepCa = { CaChoice("ca.pem", "/ca.pem") }) }
        }
        compose.waitForIdle()
    }

    @Test
    fun theListShowsTheRowsAndARowOpensItsChatUntilBack() {
        val view = FakeChatView("sam", samplePage())
        val source = FakeChatSource(views = mapOf("sam" to view))
        val set = FakeAccountSet(alex).apply { live[alex.id] = LiveAccount(source) }
        accounts(set)
        compose.onNodeWithText("Favorites").assertIsDisplayed()
        compose.onNodeWithText("Chats").assertIsDisplayed()
        compose.onNodeWithText("Hello from the e2e harness").assertIsDisplayed()
        compose.onNodeWithText("99+").assertIsDisplayed()

        compose.onNodeWithTag("chat-row-0").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("chat").assertIsDisplayed()
        compose.onNodeWithTag("chat-title").assertIsDisplayed()
        assertTrue("open sam" in source.calls)
        assertTrue(view.calls.containsAll(listOf("sync", "page")))

        compose.onNodeWithTag("chat-back").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("chat-list").assertIsDisplayed()
    }

    @Test
    fun aMutedRowShowsItsBellAndNoUnreadCount() {
        val muted = chatRow("quiet", "Hana Example", "A muted made-up chat", "Thu", unread = 4, muted = true)
        val source = FakeChatSource(ChatList(emptyList(), listOf(muted), 0u))
        val set = FakeAccountSet(alex).apply { live[alex.id] = LiveAccount(source) }
        accounts(set)
        compose.onNodeWithText("Hana Example").assertIsDisplayed()
        compose.onNodeWithTag("avatar-muted", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithTag("chat-unread", useUnmergedTree = true).assertDoesNotExist()
    }

    @Test
    fun theHeaderOfAMutedChatShowsItsBellAndNoPresenceBadge() {
        val page = samplePage()
        val view = FakeChatView("sam", page.copy(header = page.header.copy(muted = true)))
        val source = FakeChatSource(views = mapOf("sam" to view))
        val set = FakeAccountSet(alex).apply { live[alex.id] = LiveAccount(source) }
        accounts(set)
        compose.onNodeWithTag("chat-row-0").performClick()
        compose.waitForIdle()
        compose
            .onNode(hasTestTag("avatar-muted") and hasAnyAncestor(hasTestTag("chat-header")), useUnmergedTree = true)
            .assertIsDisplayed()
        compose
            .onAllNodes(hasTestTag("presence-available") and hasAnyAncestor(hasTestTag("chat-header")), true)
            .assertCountEquals(0)
    }

    @Test
    fun aChangeReadsTheListAgainAndAnotherAccountShowsItsUnreadOnTheRail() {
        val source = FakeChatSource(ChatList(emptyList(), emptyList(), 0u))
        val running = LiveAccount(source)
        // its count comes from its own list, not from the value it starts with
        val other = LiveAccount(FakeChatSource()).apply { unreadChats = 4 }
        val set =
            FakeAccountSet(alex, sam).apply {
                live[alex.id] = running
                live[sam.id] = other
            }
        accounts(set)
        compose.onNodeWithTag("chat-list-empty").assertIsDisplayed()
        compose.onNodeWithTag("rail-unread-1").assertIsDisplayed()
        compose.onNodeWithText("2").assertIsDisplayed()

        source.list = sampleList()
        compose.runOnIdle { running.changed(listOf(Change.Conversations)) }
        compose.waitForIdle()
        compose.onNodeWithText("Sam Example").assertIsDisplayed()
        assertEquals(2L, running.unreadChats)
    }

    @Test
    fun aFailedCatchUpIsNotAnEmptyListAndTryAgainCatchesUp() {
        val source = FakeChatSource(ChatList(emptyList(), emptyList(), 0u))
        val running = LiveAccount(source)
        accounts(FakeAccountSet(alex).apply { live[alex.id] = running })
        compose.onNodeWithTag("chat-list-empty").assertIsDisplayed()

        compose.runOnIdle { running.changed(listOf(Change.CatchUpFailed)) }
        compose.onNodeWithTag("chat-list-failed").assertIsDisplayed()
        compose.onNodeWithText("We couldn't load your chats").assertIsDisplayed()
        compose.onNodeWithTag("chat-list-empty").assertDoesNotExist()

        source.syncFails = MobileException.Failed("made-up")
        compose.onNodeWithTag("chat-list-retry").performClick()
        compose.waitUntil { source.calls.count { it == "sync" } == 1 }
        compose.onNodeWithTag("chat-list-failed").assertIsDisplayed()

        source.syncFails = null
        source.list = sampleList()
        compose.onNodeWithTag("chat-list-retry").performClick()
        compose.waitUntil { !running.catchUpFailed }
        compose.runOnIdle { running.changed(listOf(Change.Conversations)) }
        compose.onNodeWithText("Sam Example").assertIsDisplayed()
    }

    @Test
    fun theChatReadsAtItsNewestAndLoadsOlderMessagesAtItsTop() {
        val first = samplePage().copy(beginning = false)
        val older =
            first.copy(
                items =
                    listOf<ChatItem>(message("0", "Sam Example", "Mon 10:00", line(text("oldest")))) + first.items,
            )
        val view = FakeChatView("sam", first, older).apply { olders += Older.LOADED }
        val live = LiveAccount(FakeChatSource(views = mapOf("sam" to view)))
        var back = false
        compose.mainClock.autoAdvance = true
        compose.setContent { NgTeamsTheme(theme) { ChatScreen(live, "sam", onBack = { back = true }) } }
        compose.waitUntil(timeoutMillis = 5_000) { "read" in view.calls }
        compose.onNodeWithTag("chat-messages").performScrollToIndex(0)
        compose.waitUntil(timeoutMillis = 5_000) { "older" in view.calls }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("chat-top-more")).fetchSemanticsNodes().isNotEmpty() ||
                compose.onAllNodes(hasTestTag("chat-top-beginning")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("oldest").assertIsDisplayed()
        compose.onNodeWithTag("chat-back").performClick()
        assertTrue(back)
    }

    @Test
    fun aNewMessageThatAddsNoRowStillReads() {
        // a reply to an old post: the rows stay as they were, the message a receipt goes for does not
        val first = samplePage()
        val view = FakeChatView("sam", first, first.copy(newestReadable = "7"))
        val live = LiveAccount(FakeChatSource(views = mapOf("sam" to view)))
        compose.mainClock.autoAdvance = true
        compose.setContent { NgTeamsTheme(theme) { ChatScreen(live, "sam", onBack = {}) } }
        compose.waitUntil(timeoutMillis = 5_000) { "read" in view.calls }
        compose.runOnIdle { live.changed(listOf(Change.Messages("sam"))) }
        compose.waitForIdle()
        compose.waitUntil(timeoutMillis = 5_000) { view.calls.count { it == "read" } >= 2 }
    }

    @Test
    fun anOlderPageThatShowsNothingNewLoadsTheNextOne() {
        // the older pages hold only messages that do not show: the page stays as it was
        val view =
            FakeChatView("sam", samplePage().copy(beginning = false)).apply {
                olders += listOf(Older.LOADED, Older.LOADED)
            }
        val live = LiveAccount(FakeChatSource(views = mapOf("sam" to view)))
        compose.mainClock.autoAdvance = true
        compose.setContent { NgTeamsTheme(theme) { ChatScreen(live, "sam", onBack = {}) } }
        compose.waitUntil(timeoutMillis = 5_000) { "read" in view.calls }
        compose.onNodeWithTag("chat-messages").performScrollToIndex(0)
        compose.waitUntil(timeoutMillis = 5_000) { view.calls.count { it == "older" } >= 3 }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("chat-top-beginning")).fetchSemanticsNodes().isNotEmpty()
        }
    }

    @Test
    fun theTypingLineNamesWhoTypesUntilTheyStop() {
        val live = LiveAccount(FakeChatSource())
        compose.setContent { NgTeamsTheme(theme) { ChatScreen(live, "sam", onBack = {}) } }
        compose.waitForIdle()
        compose.runOnIdle { live.changed(listOf(Change.Typing("sam", "8:orgid:sam", true))) }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose
                .onAllNodes(
                    androidx.compose.ui.test
                        .hasText("8:orgid:sam is typing…"),
                ).fetchSemanticsNodes()
                .isNotEmpty()
        }
        compose.runOnIdle { live.changed(listOf(Change.Typing("sam", "8:orgid:sam", false))) }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose
                .onAllNodes(
                    androidx.compose.ui.test
                        .hasText("8:orgid:sam is typing…"),
                ).fetchSemanticsNodes()
                .isEmpty()
        }
    }

    @Test
    fun liveAccountCountsChangesAndLetsTypingRunOut() {
        var now = 1_000L
        val live = LiveAccount(FakeChatSource()) { now }
        live.changed(listOf(Change.Connection(ConnectionState.CONNECTED)))
        assertEquals(0, live.revision)
        live.changed(
            listOf(Change.Typing("c", "a", true), Change.Typing("c", "b", true), Change.Typing("c", null, true)),
        )
        assertEquals(listOf("a", "b"), live.typing("c"))
        assertEquals(0, live.revision)
        live.changed(listOf(Change.Typing("c", "b", false)))
        assertEquals(listOf("a"), live.typing("c"))
        now += TYPING_TIMEOUT_MS + 1
        assertEquals(emptyList<String>(), live.typing("c"))
        assertTrue(live.anyTyping())
        live.expire()
        assertFalse(live.anyTyping())
        live.changed(
            listOf(Change.Typing("d", "a", true), Change.Messages("d"), Change.Person("p"), Change.Presence("p")),
        )
        assertEquals(emptyList<String>(), live.typing("d"))
        assertEquals(1, live.revision)
        live.changed(listOf(Change.Typing("e", "a", true)))
        live.changed(listOf(Change.Typing("e", "a", false)))
        assertFalse(live.anyTyping())
        live.changed(listOf(Change.Teams, Change.Conversation("c"), Change.SignedOut))
        assertEquals(2, live.revision)
        assertEquals("99+", countText(100))
        assertEquals("99", countText(99))
    }
}
