package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** How long the list may take from the store, after the rail shows the account. */
private const val STORE_MILLIS = 3_000L

/**
 * A new process after [ChatScenariosE2eTest]: the chat list of the shown account shows within [STORE_MILLIS], with the
 * newest chats and the preview of the last message. The server stays on, so a quick catch-up can also show these
 * rows: the test does not prove that they come from the store.
 */
@RunWith(AndroidJUnit4::class)
class ChatsRestartE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun aNewProcessShowsTheChatListQuickly() {
        compose.waitForTag("accounts")
        compose.waitForShown("Alex Example")
        compose.waitUntil(STORE_MILLIS) {
            rowOf("Sam Example", "A made-up message to the muted chat") && rowOf("Made-up chat 30", null)
        }
        compose.shot("chats-after-restart")
    }

    /** Whether a row of the list shows [name], and [preview] when it is set. */
    private fun rowOf(
        name: String,
        preview: String?,
    ): Boolean {
        var matcher = hasClickAction() and hasAnyDescendant(hasText(name)) and hasAnyAncestor(hasTestTag("chat-rows"))
        if (preview != null) matcher = matcher and hasAnyDescendant(hasText(preview, substring = true))
        return compose.onAllNodes(matcher, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
    }
}
