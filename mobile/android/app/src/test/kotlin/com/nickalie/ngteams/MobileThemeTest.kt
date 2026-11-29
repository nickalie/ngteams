package com.nickalie.ngteams

import com.nickalie.ngteams.core.ffi.Config
import com.nickalie.ngteams.core.ffi.Mobile
import com.nickalie.ngteams.core.ffi.PlatformException
import com.nickalie.ngteams.ui.theme.DARK_KEY
import com.nickalie.ngteams.ui.theme.LIGHT_KEY
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class MobileThemeTest {
    @get:Rule
    val dir = TemporaryFolder()

    @Test
    fun withoutASavedChoiceTheThemeFollowsTheSystem() =
        runTest {
            val files = dir.newFolder("files")
            val mobile =
                Mobile.start(Config(files.absolutePath, dir.newFolder("logs").absolutePath, NoKeyPlatform))
            assertEquals(LIGHT_KEY, mobile.activeTheme(systemDark = false).key)
            assertEquals(DARK_KEY, mobile.activeTheme(systemDark = true).key)
            assertEquals(emptyList<Any>(), mobile.accounts())
        }

    @Test
    fun thePlatformHasNoKey() {
        assertThrows(PlatformException.Key::class.java) { NoKeyPlatform.seal(byteArrayOf(1)) }
        assertThrows(PlatformException.Key::class.java) { NoKeyPlatform.open(byteArrayOf(1)) }
    }
}
