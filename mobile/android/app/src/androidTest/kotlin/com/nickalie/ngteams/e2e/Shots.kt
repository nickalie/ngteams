package com.nickalie.ngteams.e2e

import android.graphics.Bitmap
import android.os.SystemClock
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.fail
import java.io.File

// the screen shows the frame of an idle composition some time later; a shot before it shows the old values
private const val FRAME_MS = 1000L

/** A screen that does not draw a node within this time fails the check. */
private const val DRAWN_MILLIS = 10_000L

/** Saves a shot of the screen as [name].png in the external files of the app (`qa-shots`), for adb pull. */
fun ComposeTestRule.shot(name: String) {
    val instrumentation = InstrumentationRegistry.getInstrumentation()
    val dir = checkNotNull(instrumentation.targetContext.getExternalFilesDir("qa-shots"))
    waitForIdle()
    SystemClock.sleep(FRAME_MS)
    instrumentation.waitForIdleSync()
    val bitmap = instrumentation.uiAutomation.takeScreenshot() ?: return
    File(dir, "$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
}

/**
 * Fails unless the screen draws each node with one of [tags]: in a shot of the screen, the area of the node has more
 * than one color (its text or glyph on its background). The semantics tree alone does not show that the screen draws
 * the node.
 */
fun ComposeTestRule.assertDrawn(vararg tags: String) {
    val instrumentation = InstrumentationRegistry.getInstrumentation()
    val deadline = SystemClock.uptimeMillis() + DRAWN_MILLIS
    var blank = tags.toList()
    while (blank.isNotEmpty() && SystemClock.uptimeMillis() < deadline) {
        waitForIdle()
        SystemClock.sleep(FRAME_MS)
        val screen = instrumentation.uiAutomation.takeScreenshot() ?: continue
        blank = tags.filterNot { screen.drawsArea(this, it) }
    }
    if (blank.isNotEmpty()) fail("the screen does not draw $blank: each area is one color")
}

private fun Bitmap.drawsArea(
    rule: ComposeTestRule,
    tag: String,
): Boolean {
    val bounds = rule.onNodeWithTag(tag, useUnmergedTree = true).fetchSemanticsNode().boundsInWindow
    val left = bounds.left.toInt().coerceIn(0, width - 1)
    val top = bounds.top.toInt().coerceIn(0, height - 1)
    val right = bounds.right.toInt().coerceIn(left + 1, width)
    val bottom = bounds.bottom.toInt().coerceIn(top + 1, height)
    val first = getPixel(left, top)
    return (top until bottom).any { y -> (left until right).any { x -> getPixel(x, y) != first } }
}
