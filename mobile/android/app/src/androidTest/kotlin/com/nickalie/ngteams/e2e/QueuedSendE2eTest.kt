package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** How long the outbox may take to try the post and fail to reach the server. */
private const val QUEUE_MILLIS = 60_000L

/** The message that waits in the outbox while the server is out of reach. */
internal const val QUEUED = "A made-up message while the network is down"

/**
 * A message sent while the server is out of reach waits in the outbox under the message's state. The class ends with
 * it unsent, and its process ends with it: [QueuedSendRestartE2eTest] continues in a new process.
 */
@RunWith(AndroidJUnit4::class)
class QueuedSendE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun aMessageWaitsWhileTheServerIsOutOfReach() {
        compose.openSamChat()
        Harness.peerDoes("block")
        compose.write(QUEUED)
        compose.onNodeWithTag("composer-send").performClick()
        compose.waitUntil(QUEUE_MILLIS) { compose.inChat(QUEUED) }
        compose.waitUntil(QUEUE_MILLIS) { compose.exists(hasTestTag("message-note")) }
        compose.shot("composer-queued")
    }
}
