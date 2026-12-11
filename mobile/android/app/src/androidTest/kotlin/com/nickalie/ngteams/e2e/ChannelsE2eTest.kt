package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/** The teams load and the server answers on the emulator: a catch-up can take some seconds. */
private const val CHANNEL_MILLIS = 60_000L

/** The harness's team, channel, post and reply (`examples/android_e2e_harness.rs`). */
private const val TEAM = "Made-up Team"
private const val CHANNEL = "Plans"
private const val POST = "A made-up post from the harness"
private const val REPLY = "A made-up reply from the harness"

/**
 * Teams and channels against the harness's team: the team and its channels in the Teams tab, the harness's post and a
 * new one of the peer in the channel, a post and a mention of the channel from the picker that reach the peer as a
 * channel mention, and a reply in the post's thread that reaches the post's chain.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class ChannelsE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun a_theChannelShowsTheHarnessPostAndANewPostOfThePeer() {
        compose.openChannel()
        compose.waitUntil(CHANNEL_MILLIS) { compose.inChat(POST) }
        compose.waitUntil(CHANNEL_MILLIS) { compose.exists(hasText("1 reply")) }
        Harness.peerDoes("post A made-up post that comes later")
        compose.waitUntil(CHANNEL_MILLIS) { compose.inChat("A made-up post that comes later") }
        compose.shot("channel")
    }

    @Test
    fun b_aPostAndAChannelMentionReachThePeer() {
        compose.openChannel()
        compose.write("A made-up post from the box")
        compose.sendBox()
        Harness.peerDoes("seen-post A made-up post from the box")

        compose.write("Look @$CHANNEL")
        compose.waitUntil(CHANNEL_MILLIS) {
            compose.exists(hasTestTag("mention-candidate-0") or hasTestTag("mention-candidate-1"))
        }
        compose.shot("channel-mention-picker")
        val channel = hasText("Notify everyone in this channel")
        compose.waitUntil(CHANNEL_MILLIS) { compose.exists(channel) }
        compose.onAllNodes(channel, useUnmergedTree = true)[0].performClick()
        compose.onNodeWithTag("composer-text").performTextInput("a made-up channel mention")
        compose.sendBox()
        Harness.peerDoes("seen-channel-mention a made-up channel mention")
    }

    @Test
    fun c_aReplyInTheThreadReachesThePost() {
        compose.openChannel()
        // the newest posts show first: the harness's post is above them
        val replies = hasText("1 reply")
        compose.waitUntil(CHANNEL_MILLIS) {
            runCatching { compose.onNodeWithTag("chat-messages").performScrollToNode(replies) }.isSuccess
        }
        compose.onAllNodes(replies, useUnmergedTree = true)[0].performClick()
        compose.waitUntil(CHANNEL_MILLIS) { compose.title("Thread") }
        compose.waitUntil(CHANNEL_MILLIS) { compose.inChat(REPLY) }
        compose.write("A made-up reply from the box")
        compose.shot("thread")
        compose.sendBox()
        Harness.peerDoes("seen-thread-reply A made-up reply from the box")
        compose.waitUntil(CHANNEL_MILLIS) { compose.inChat("A made-up reply from the box") }
        compose.onNodeWithTag("chat-back").performClick()
        compose.waitUntil(CHANNEL_MILLIS) { compose.title(CHANNEL) }
    }
}

/** Shows Alex's Teams tab, and opens the harness's channel there. */
private fun ComposeTestRule.openChannel() {
    showAlexChats()
    onNodeWithTag("tab-teams").performClick()
    waitForTag("teams-list")
    waitUntil(CHANNEL_MILLIS) { exists(hasText(TEAM)) }
    val row = hasTestTag("channel-row") and hasAnyAncestor(hasTestTag("team-rows"))
    val plans = hasText(CHANNEL) and hasAnyAncestor(row)
    waitUntil(CHANNEL_MILLIS) { exists(plans) }
    onAllNodes(plans, useUnmergedTree = true)[0].performClick()
    waitForTag("chat")
    waitForTag("composer-text")
    waitUntil(CHANNEL_MILLIS) { title(CHANNEL) }
}
