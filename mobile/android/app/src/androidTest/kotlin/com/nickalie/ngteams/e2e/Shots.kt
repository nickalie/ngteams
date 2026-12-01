package com.nickalie.ngteams.e2e

import android.graphics.Bitmap
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File

/** Saves a shot of the screen as [name].png in the external files of the app (`qa-shots`), for adb pull. */
fun shot(name: String) {
    val instrumentation = InstrumentationRegistry.getInstrumentation()
    val dir = checkNotNull(instrumentation.targetContext.getExternalFilesDir("qa-shots"))
    instrumentation.waitForIdleSync()
    val bitmap = instrumentation.uiAutomation.takeScreenshot() ?: return
    File(dir, "$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
}
