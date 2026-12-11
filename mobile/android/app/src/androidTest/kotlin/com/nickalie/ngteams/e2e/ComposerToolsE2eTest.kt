package com.nickalie.ngteams.e2e

import android.content.res.Configuration
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.AndroidComposeTestRule
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextInputSelection
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.TextRange
import androidx.test.espresso.Espresso
import androidx.test.ext.junit.rules.ActivityScenarioRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.Assert.assertEquals
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/** How long a write may take to reach the server and come back. */
private const val WRITE_MILLIS = 60_000L

private const val POINTS = "A made-up point to edit\nA made-up second point to edit"
private const val QUOTED = "A made-up quoted line to edit"

// the box shows each line of a list or a quote with its mark in front, and its text holds what it shows
private const val BULLET = "\u2022 "
private const val QUOTE = "\u2503 "

/**
 * The list, quote and Link tools, as a user meets them: an edit loads a list and a quote back; Enter on an empty item
 * or quote line ends it; Link refuses a bad address, shows a link to change, and removes it; the new controls in the
 * dark theme.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class ComposerToolsE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun a_anEditLoadsAListAndAQuoteBack() {
        compose.openSamChat()
        compose.showFormatBar()
        compose.onNodeWithTag("format-bullets").performClick()
        compose.write(POINTS)
        compose.sendBox()
        Harness.peerDoes("seen <ul><li>A made-up point to edit</li>")
        compose.onNodeWithTag("format-quote").performClick()
        compose.write(QUOTED)
        compose.sendBox()
        Harness.peerDoes("seen <blockquote><p>$QUOTED</p></blockquote>")

        compose.scrollTo("A made-up point to edit")
        compose.longPress("A made-up point to edit")
        compose.onNodeWithTag("sheet-edit").performClick()
        compose.waitForTag("composer-editing")
        compose.holds(POINTS.lines().joinToString("\n") { BULLET + it }, "composer-edit-list")
        compose.showFormatBar()
        compose.onNodeWithTag("format-bullets").assertIsOn()
        compose.write("A made-up point to edit\nA made-up changed point")
        compose.sendBox()
        Harness.peerDoes("seen-edited <ul><li>A made-up point to edit</li><li>A made-up changed point</li></ul>")

        compose.scrollTo(QUOTED)
        compose.longPress(QUOTED)
        compose.onNodeWithTag("sheet-edit").performClick()
        compose.waitForTag("composer-editing")
        compose.holds(QUOTE + QUOTED, "composer-edit-quote")
        compose.onNodeWithTag("format-quote").assertIsOn()
        compose.write("A made-up quoted line, edited")
        compose.sendBox()
        Harness.peerDoes("seen-edited <blockquote><p>A made-up quoted line, edited</p></blockquote>")
    }

    @Test
    fun b_enterOnAnEmptyItemOrQuoteLineEndsIt() {
        compose.openSamChat()
        compose.showFormatBar()
        compose.onNodeWithTag("format-bullets").performClick()
        compose.write("A made-up item before the end")
        compose.endTheBlock("format-bullets", BULLET, "A made-up item before the end", "composer-list-ended")
        compose.onNodeWithTag("composer-text").performTextInput("A made-up line after the list")
        compose.sendBox()
        Harness.peerDoes("seen <ul><li>A made-up item before the end</li></ul><p>A made-up line after the list</p>")

        compose.onNodeWithTag("format-quote").performClick()
        compose.write("A made-up quote before the end")
        compose.endTheBlock("format-quote", QUOTE, "A made-up quote before the end", "composer-quote-ended")
        compose.onNodeWithTag("composer-text").performTextInput("A made-up line after the quote")
        compose.sendBox()
        Harness.peerDoes(
            "seen <blockquote><p>A made-up quote before the end</p></blockquote><p>A made-up line after the quote</p>",
        )
    }

    @Test
    fun c_linkRefusesABadAddressAndRemovesALink() {
        compose.openSamChat()
        compose.showFormatBar()
        compose.write("A made-up link to remove: ")
        compose.onNodeWithTag("format-link").performClick()
        compose.waitForTag("link-dialog")
        check(!compose.exists(hasTestTag("link-remove"))) { "Link shows Remove link with no link at the cursor" }
        compose.onNodeWithTag("link-insert").assertIsNotEnabled()
        for (bad in listOf("not an address", "javascript:alert(1)", "ftp://example.com/made-up")) {
            compose.onNodeWithTag("link-address").performTextReplacement(bad)
            compose.waitForIdle()
            compose.onNodeWithTag("link-insert").assertIsNotEnabled()
        }
        compose.shot("composer-link-refused")
        compose.onNodeWithTag("link-text").performTextReplacement("the made-up old link")
        compose.onNodeWithTag("link-address").performTextReplacement("example.com/made-up-old")
        compose.onNodeWithTag("link-insert").assertIsEnabled().performClick()
        val box = "A made-up link to remove: the made-up old link"
        compose.holds(box, "composer-link-inserted")

        compose.onNodeWithTag("composer-text").performTextInputSelection(TextRange(box.length - 3))
        compose.onNodeWithTag("format-link").performClick()
        compose.waitForTag("link-remove")
        assertEquals("the made-up old link", compose.fieldText("link-text"))
        assertEquals("https://example.com/made-up-old", compose.fieldText("link-address"))
        compose.shot("composer-link-remove")
        compose.onNodeWithTag("link-remove").performClick()
        compose.waitForNoTag("link-dialog")
        compose.onNodeWithTag("format-link").performClick()
        compose.waitForTag("link-dialog")
        check(!compose.exists(hasTestTag("link-remove"))) { "the link is still there after Remove link" }
        compose.onNodeWithTag("link-cancel").performClick()
        compose.waitForNoTag("link-dialog")
        compose.sendBox()
        Harness.peerDoes("seen <p>$box</p>")
    }

    @Test
    fun d_theNewControlsShowInTheDarkTheme() {
        shell("cmd uimode night yes")
        try {
            compose.waitUntil(WRITE_MILLIS) { compose.isNight() }
            compose.openSamChat()
            compose.showFormatBar()
            compose.onNodeWithTag("format-bullets").performClick()
            compose.write("A made-up dark point\nA made-up second dark point")
            compose.shot("dark-composer-bullets")
            check(compose.drawsDark("format-bar")) { "the format bar does not draw the dark theme" }
            compose.onNodeWithTag("format-link").performClick()
            compose.waitForTag("link-dialog")
            compose.shot("dark-composer-link-dialog")
            compose.onNodeWithTag("link-cancel").performClick()
            compose.waitForNoTag("link-dialog")
            compose.onNodeWithTag("composer-emoji").performClick()
            compose.waitForTag("emoji-picker")
            compose.shot("dark-composer-emoji-picker")
            Espresso.pressBack()
            compose.waitForNoTag("emoji-picker")
            compose.write("")
        } finally {
            shell("cmd uimode night no")
        }
    }
}

/**
 * Types Enter two times after [line]: the first makes a new line of the [tool]'s kind, with its [mark], and the second
 * ends it.
 */
private fun ComposeTestRule.endTheBlock(
    tool: String,
    mark: String,
    line: String,
    name: String,
) {
    onNodeWithTag("composer-text").performTextInput("\n")
    val next = runCatching { waitUntil(KEPT_MILLIS) { boxText() == "$mark$line\n$mark" } }
    check(next.isSuccess) { "after one Enter, the box holds \"${boxText()}\"" }
    onNodeWithTag(tool).assertIsOn()
    onNodeWithTag("composer-text").performTextInput("\n")
    waitForIdle()
    shot(name)
    assertEquals("$mark$line\n", boxText())
    onNodeWithTag(tool).assertIsOff()
}

/** Scrolls the chat to the message that shows [text]: the list composes only the messages near its view. */
private fun ComposeTestRule.scrollTo(text: String) {
    waitUntil(WRITE_MILLIS) {
        runCatching { onNodeWithTag("chat-messages").performScrollToNode(hasText(text, substring = true)) }.isSuccess
    }
}

/** Whether the activity shows in the night mode of the system: the app then takes the dark theme. */
private fun AndroidComposeTestRule<ActivityScenarioRule<MainActivity>, MainActivity>.isNight(): Boolean {
    var night = false
    activityRule.scenario.onActivity { activity ->
        val mode = activity.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        night = mode == Configuration.UI_MODE_NIGHT_YES
    }
    return night
}

/** Whether most pixels of the node with [tag] are dark: the app draws the dark theme, not only the system mode. */
private fun ComposeTestRule.drawsDark(tag: String): Boolean {
    val pixels = onNodeWithTag(tag).captureToImage().toPixelMap()
    val light =
        (0 until pixels.height).sumOf { y ->
            (0 until pixels.width).count { x -> pixels[x, y].luminance() > 0.5f }
        }
    return light * 2 < pixels.width * pixels.height
}
