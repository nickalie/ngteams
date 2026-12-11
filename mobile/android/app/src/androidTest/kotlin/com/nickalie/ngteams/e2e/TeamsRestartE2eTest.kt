package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The harness's team and channel (`examples/android_e2e_harness.rs`). */
private const val TEAM = "Made-up Team"
private const val CHANNEL = "Plans"

/**
 * In a new process after the class before it ended in a thread: the Teams tab shows the teams, the channel read
 * before stays read, the channel shows its posts and the thread its replies, and "Back" goes from the thread to the
 * channel. The server stays on, so a quick catch-up can also show them.
 */
@RunWith(AndroidJUnit4::class)
class TeamsRestartE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun aNewProcessShowsTheTeamsAChannelAndAThread() {
        compose.showTeams()
        compose.waitFor("$CHANNEL shows") { compose.exists(channelNamed(CHANNEL)) }
        compose.shot("teams-after-restart")
        check(!compose.bold(channelNamed(CHANNEL))) { "$CHANNEL is unread after a restart" }
        check(!compose.bold(teamNamed(TEAM))) { "$TEAM is unread after a restart" }
        compose.openTeamChannel(CHANNEL)
        compose.waitFor("the channel shows its newest post") {
            compose.inChat("a made-up team mention", substring = true)
        }
        compose.shot("channel-after-restart")
        compose.openThread()
        compose.waitFor("the thread shows the new reply") { compose.inChat("A made-up second reply") }
        compose.shot("thread-after-restart")
        compose.onNodeWithTag("chat-back").performClick()
        compose.waitFor("\"Back\" shows $CHANNEL") { compose.title(CHANNEL) }
        compose.onNodeWithTag("chat-back").performClick()
        compose.waitForTag("teams-list")
        compose.onNodeWithTag("tab-chat").performClick()
        compose.waitForTag("chat-rows")
    }
}
