package com.nickalie.ngteams

import com.nickalie.ngteams.core.ffi.Config
import com.nickalie.ngteams.core.ffi.FirstRunChoices
import com.nickalie.ngteams.core.ffi.FirstRunStatus
import com.nickalie.ngteams.core.ffi.Mobile
import com.nickalie.ngteams.ui.theme.DARK_KEY
import com.nickalie.ngteams.ui.theme.LIGHT_KEY
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class MobileThemeTest {
    @get:Rule
    val dir = TemporaryFolder()

    @Test
    fun withoutSavedChoicesTheThemeFollowsTheSystemAndTheFirstRunWaits() =
        runTest {
            val files = dir.newFolder("files")
            val mobile =
                Mobile.start(Config(files.absolutePath, dir.newFolder("logs").absolutePath, testPlatform()))
            assertEquals(LIGHT_KEY, mobile.activeTheme(systemDark = false).key)
            assertEquals(DARK_KEY, mobile.activeTheme(systemDark = true).key)
            assertEquals(emptyList<Any>(), mobile.accounts())
            // Gradle gives each test class its own JVM, and so this test its own facade over these folders
            assertEquals(FirstRunStatus(false, FirstRunChoices(true, true, true), false), mobile.firstRun())
        }
}
