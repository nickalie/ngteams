package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText

/** The facade answers on its own threads: a cold start or a sign-in on the emulator can take some seconds. */
private const val WAIT_MILLIS = 30_000L

/** Waits until a node with [tag] exists. */
fun ComposeTestRule.waitForTag(tag: String) {
    waitUntil(WAIT_MILLIS) { onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty() }
}

/** Waits until a node with [text] (or, if [substring], a node that holds it) exists. */
fun ComposeTestRule.waitForText(
    text: String,
    substring: Boolean = false,
) {
    waitUntil(WAIT_MILLIS) { onAllNodesWithText(text, substring = substring).fetchSemanticsNodes().isNotEmpty() }
}

/** Waits until no node with [tag] exists. */
fun ComposeTestRule.waitForNoTag(tag: String) {
    waitUntil(WAIT_MILLIS) { onAllNodesWithTag(tag).fetchSemanticsNodes().isEmpty() }
}
