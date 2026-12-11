package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextReplacement
import com.nickalie.ngteams.Accounts
import com.nickalie.ngteams.core.ffi.MentionTarget
import com.nickalie.ngteams.core.ffi.TeamList
import com.nickalie.ngteams.core.ffi.TeamsState
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.chats.Target
import com.nickalie.ngteams.ui.chats.backFrom
import com.nickalie.ngteams.ui.chats.channelTarget
import com.nickalie.ngteams.ui.chats.threadTarget
import com.nickalie.ngteams.ui.signin.CaChoice
import com.nickalie.ngteams.ui.theme.LIGHT_KEY
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * Teams and channels of a running account: the Teams tab, a channel that opens its posts, a post's thread that opens
 * from "Reply" and closes back to the channel, a reply and a post with a mention of the channel, and the list's notes.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class TeamsFlowTest {
    @get:Rule
    val compose = createComposeRule()

    private val alex = account("alex@example.test", "Alex Example")
    private val theme = themes().first { it.key == LIGHT_KEY }

    private fun accounts(source: FakeChatSource) {
        val set = FakeAccountSet(alex).apply { live[alex.id] = LiveAccount(source) }
        compose.setContent {
            NgTeamsTheme(theme) { Accounts(set, FakeSignIns(), keepCa = { CaChoice("ca.pem", "/ca.pem") }) }
        }
        compose.waitForIdle()
        compose.onNodeWithTag("tab-teams").performClick()
        compose.waitForIdle()
    }

    @Test
    fun aChannelOpensItsPostsAndAPostItsThreadUntilBack() {
        val channel = FakeChatView(CHANNEL, channelPage())
        val thread = FakeChatView(CHANNEL, threadPage())
        val source =
            FakeChatSource(
                views = mapOf(channelTarget(CHANNEL) to channel, threadTarget(CHANNEL, "101") to thread),
            )
        accounts(source)
        compose.onNodeWithTag("teams-list").assertIsDisplayed()
        compose.onNodeWithText("Quiet corner").assertDoesNotExist()
        compose.onNodeWithTag("see-all-channels").performClick()
        compose.onNodeWithText("Quiet corner").assertIsDisplayed()

        compose.onNodeWithText("Plans").performClick()
        compose.waitForIdle()
        assertTrue("channel $CHANNEL" in source.calls)
        compose.onNodeWithTag("chat-subtitle").assertIsDisplayed()
        compose.onNodeWithText("Made-up Team").assertIsDisplayed()
        compose.onNodeWithText("Message in Plans").assertIsDisplayed()
        assertTrue(channel.calls.containsAll(listOf("sync", "page")))

        compose.onNodeWithTag("chat-messages").performScrollToNode(hasTestTag("replies-101"))
        compose.onNodeWithTag("replies-101").performClick()
        compose.waitForIdle()
        assertTrue("thread $CHANNEL 101" in source.calls)
        compose.onNodeWithText("Reply in thread").assertIsDisplayed()
        compose.onNodeWithTag("composer-text").performTextReplacement("A made-up reply")
        compose.onNodeWithTag("composer-send").performClick()
        compose.waitUntil(timeoutMillis = 5_000) { thread.sent.isNotEmpty() }
        assertEquals(
            "A made-up reply",
            thread.sent
                .single()
                .first.text,
        )

        compose.onNodeWithTag("chat-back").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("Message in Plans").assertIsDisplayed()
        compose.onNodeWithTag("chat-back").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("teams-list").assertIsDisplayed()
    }

    @Test
    fun aPostMentionsTheChannelFromThePicker() {
        val channel = FakeChatView(CHANNEL, channelPage()).apply { candidates = placeCandidates() }
        accounts(FakeChatSource(views = mapOf(channelTarget(CHANNEL) to channel)))
        compose.onNodeWithText("Plans").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("composer-text").performTextReplacement("Look @Pla")
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("mention-candidate-0")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("mention-candidate-0").performClick()
        compose.onNodeWithTag("composer-send").performClick()
        compose.waitUntil(timeoutMillis = 5_000) { channel.sent.isNotEmpty() }
        val mention =
            channel.sent
                .single()
                .first.mentions
                .single()
        assertEquals(CHANNEL, mention.mri)
        assertEquals(MentionTarget.CHANNEL, mention.kind)
    }

    @Test
    fun theListSaysWhenTheTeamsAreNotThere() {
        accounts(FakeChatSource(teamList = TeamList(TeamsState.LOADING, "Loading teams…", emptyList(), emptyList())))
        compose.onNodeWithText("Loading teams…").assertIsDisplayed()
    }

    @Test
    fun targetsNameChatsChannelsAndThreads() {
        assertEquals(Target.Chat("sam"), Target.of("sam"))
        assertEquals(Target.Channel(CHANNEL), Target.of(channelTarget(CHANNEL)))
        assertEquals(Target.Thread(CHANNEL, "101"), Target.of(threadTarget(CHANNEL, "101")))
        assertEquals(Target.Chat("thread|broken"), Target.of("thread|broken"))
        assertEquals(channelTarget(CHANNEL), backFrom(threadTarget(CHANNEL, "101")))
        assertNull(backFrom(channelTarget(CHANNEL)))
        assertNull(backFrom("sam"))
    }
}
