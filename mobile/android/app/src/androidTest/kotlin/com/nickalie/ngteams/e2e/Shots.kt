package com.nickalie.ngteams.e2e

import android.graphics.Bitmap
import android.os.SystemClock
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File

// the screen shows the frame of an idle composition some time later; a shot before it shows the old values
private const val FRAME_MS = 1000L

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
