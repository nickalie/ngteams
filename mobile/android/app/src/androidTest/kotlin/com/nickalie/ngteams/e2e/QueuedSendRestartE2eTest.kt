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

/** How long the chat may take to show the message that an earlier process left. */
private const val LEFT_MILLIS = 60_000L

/**
 * A new process after [QueuedSendE2eTest], with the server in reach again. The outbox kept the message through the
 * process kill. It does not send it by itself: the outbox sends a row that an earlier process left only on the
 * user's "Send again". The tap sends it, and the peer's client gets it once.
 */
@RunWith(AndroidJUnit4::class)
class QueuedSendRestartE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun theQueuedMessageGoesOutOnSendAgainAfterTheRestart() {
        Harness.peerDoes("unblock")
        compose.openSamChat()
        compose.waitUntil(LEFT_MILLIS) { compose.inChat(QUEUED) }
        compose.waitUntil(LEFT_MILLIS) { compose.exists(hasTestTag("message-send-again")) }
        compose.shot("composer-left-by-earlier-session")
        compose.onNodeWithTag("message-send-again").performClick()
        if (compose.exists(hasTestTag("send-again-dialog"))) {
            compose.onNodeWithTag("send-again-confirm").performClick()
        }
        Harness.peerDoes("seen-once $QUEUED")
        compose.waitUntil(LEFT_MILLIS) { !compose.exists(hasTestTag("message-send-again")) }
        compose.shot("composer-sent-after-restart")
    }
}
