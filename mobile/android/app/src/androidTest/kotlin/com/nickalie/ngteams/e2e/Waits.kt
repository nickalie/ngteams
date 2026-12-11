package com.nickalie.ngteams.e2e

import android.content.res.Configuration
import android.os.SystemClock
import android.view.WindowInsets
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.AndroidComposeTestRule
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.lifecycle.Lifecycle
import androidx.test.ext.junit.rules.ActivityScenarioRule
import androidx.test.platform.app.InstrumentationRegistry
import com.nickalie.ngteams.MainActivity

/** The facade answers on its own threads: a cold start or a sign-in on the emulator can take some seconds. */
private const val WAIT_MILLIS = 30_000L

/**
 * How long a node must stay in the same place before a tap. A sheet that opens and the keyboard move the nodes frame by
 * frame, outside the idle state of Compose: the shot after a tap then shows a node between two places.
 */
private const val STILL_MILLIS = 300L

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

/**
 * Waits until the account named [name] shows: its avatar is the shown one on the rail. The pane of a running account
 * shows its chats, not its name.
 */
fun ComposeTestRule.waitForShown(name: String) {
    waitUntil(WAIT_MILLIS) {
        onAllNodes(hasTestTag("rail-status") and hasContentDescription(name)).fetchSemanticsNodes().isNotEmpty()
    }
}

/**
 * Waits until the first node that [matcher] finds shows in the window that has the focus, and stays in the same place
 * on the screen for [STILL_MILLIS].
 */
fun ComposeTestRule.waitUntilStill(
    matcher: SemanticsMatcher,
    useUnmergedTree: Boolean = false,
) {
    var last: Place? = null
    var since = 0L
    waitUntil(WAIT_MILLIS) {
        val place = placeOf(onAllNodes(matcher, useUnmergedTree).fetchSemanticsNodes().firstOrNull())
        val now = SystemClock.uptimeMillis()
        if (place == null || place != last) {
            last = place
            since = now
            false
        } else {
            now - since >= STILL_MILLIS
        }
    }
}

/**
 * Clicks the node with [tag] when it is still (see [waitUntilStill]) through its click action, as TalkBack does. A
 * touch can start a drag instead: a modal sheet and a list take a touch for their drag while they animate or scroll,
 * also when the node no longer moves. The action does not run the frames and the coroutines that follow it, so this
 * waits for them: a harness call after a tap must see the write of the tap.
 */
fun ComposeTestRule.tap(tag: String) {
    waitUntilStill(hasTestTag(tag))
    onNodeWithTag(tag).performSemanticsAction(SemanticsActions.OnClick)
    waitForIdle()
}

/**
 * Clicks the first node that [matcher] takes in the unmerged tree, as [tap] does with a tag: when it is still, through
 * its click action.
 */
fun ComposeTestRule.tap(matcher: SemanticsMatcher) {
    waitUntilStill(matcher, useUnmergedTree = true)
    onAllNodes(matcher, useUnmergedTree = true)[0].performSemanticsAction(SemanticsActions.OnClick)
    waitForIdle()
}

/**
 * Puts [text] in the field with [tag]. The field takes the focus, and the system can show the keyboard for it: then
 * this waits until the keyboard shows and the field is still.
 */
fun ComposeTestRule.typeIn(
    tag: String,
    text: String,
) {
    onNodeWithTag(tag).performTextReplacement(text)
    waitForKeyboard(tag)
}

/**
 * If the field with [tag] has the focus and the system shows a keyboard, waits until it shows. Then waits until the
 * field is still.
 */
fun ComposeTestRule.waitForKeyboard(tag: String) {
    val focused = onNodeWithTag(tag).fetchSemanticsNode().config.getOrNull(SemanticsProperties.Focused) == true
    if (focused && softKeyboardShows()) {
        val shows = runCatching { waitUntil(WAIT_MILLIS) { keyboardShowsOver(tag) } }
        check(shows.isSuccess) { "the keyboard does not show for the field $tag" }
    }
    waitUntilStill(hasTestTag(tag))
}

/** Where a node shows on the screen: its place and its size. */
private data class Place(
    val x: Float,
    val y: Float,
    val width: Int,
    val height: Int,
)

/** The place of [node], or null if it is absent or its window does not have the focus. */
private fun ComposeTestRule.placeOf(node: SemanticsNode?): Place? {
    node ?: return null
    var place: Place? = null
    runOnUiThread {
        val view = (node.root as? ViewRootForTest)?.view
        if (node.layoutInfo.isAttached && view?.hasWindowFocus() == true) {
            val at = node.positionOnScreen
            place = Place(at.x, at.y, node.size.width, node.size.height)
        }
    }
    return place
}

/** Whether the window of the node with [tag] shows the keyboard. */
private fun ComposeTestRule.keyboardShowsOver(tag: String): Boolean {
    val node = onAllNodesWithTag(tag).fetchSemanticsNodes().firstOrNull() ?: return false
    var shows = false
    runOnUiThread {
        val view = (node.root as? ViewRootForTest)?.view
        shows = view?.rootWindowInsets?.isVisible(WindowInsets.Type.ime()) == true
    }
    return shows
}

/**
 * Whether the system shows the on-screen keyboard for a focused field: the rule of the input method service. With a
 * hardware keyboard, it shows only if the setting asks for it.
 */
private fun softKeyboardShows(): Boolean {
    val config =
        InstrumentationRegistry
            .getInstrumentation()
            .targetContext.resources.configuration
    val hardware =
        config.keyboard != Configuration.KEYBOARD_NOKEYS &&
            config.hardKeyboardHidden != Configuration.HARDKEYBOARDHIDDEN_YES
    return !hardware || shell("settings get secure show_ime_with_hard_keyboard").trim() == "1"
}

/** Types [text] at the cursor of the field with [tag], then waits as [typeIn] does. */
fun ComposeTestRule.typeAtCursor(
    tag: String,
    text: String,
) {
    onNodeWithTag(tag).performTextInput(text)
    waitForKeyboard(tag)
}

/**
 * Sets the night mode of the system to [night] and waits until the activity of the test shows in it and is resumed.
 * A change of the night mode makes Android create the activity again. Until the new activity is created, the scenario
 * has no activity, and a recreate or an onActivity in that time fails.
 */
fun AndroidComposeTestRule<ActivityScenarioRule<MainActivity>, MainActivity>.useNightMode(night: Boolean) {
    shell(if (night) "cmd uimode night yes" else "cmd uimode night no")
    waitUntil(WAIT_MILLIS) { shownNight() == night }
}

private fun AndroidComposeTestRule<ActivityScenarioRule<MainActivity>, MainActivity>.shownNight(): Boolean? {
    val scenario = activityRule.scenario
    if (scenario.state != Lifecycle.State.RESUMED) return null
    var night: Boolean? = null
    runCatching {
        scenario.onActivity { activity ->
            val mode = activity.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
            night = mode == Configuration.UI_MODE_NIGHT_YES
        }
    }
    return night
}
