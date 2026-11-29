package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onAllNodesWithTag

/** The facade answers on its own threads: a cold start on the emulator can take some seconds. */
private const val WAIT_MILLIS = 20_000L

/** Waits until a node with [tag] exists. */
fun ComposeTestRule.waitForTag(tag: String) {
    waitUntil(WAIT_MILLIS) { onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty() }
}
