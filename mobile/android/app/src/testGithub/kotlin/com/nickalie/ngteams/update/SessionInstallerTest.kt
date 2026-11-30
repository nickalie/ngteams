package com.nickalie.ngteams.update

import android.content.Context
import android.content.pm.PackageInstaller
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowPackageInstaller
import java.io.File
import java.io.IOException

/** [SessionInstaller] over the PackageInstaller of Robolectric, with a synthetic APK. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], shadows = [SessionInstallerTest.PlatformPackageInstaller::class])
class SessionInstallerTest {
    /** Throws for a session that it does not hold, as the platform does. */
    @Implements(PackageInstaller::class)
    class PlatformPackageInstaller : ShadowPackageInstaller() {
        @Implementation
        override fun abandonSession(sessionId: Int) {
            if (getSessionInfo(sessionId) == null) throw SecurityException("no session $sessionId")
            super.abandonSession(sessionId)
        }
    }

    @get:Rule
    val folder = TemporaryFolder()

    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val platform: PackageInstaller = context.packageManager.packageInstaller
    private val installer = SessionInstaller(context)

    @Test
    fun theShadowThrowsForAnAbandonedSession() {
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        val id = platform.createSession(params)
        platform.abandonSession(id)
        assertThrows(SecurityException::class.java) { platform.abandonSession(id) }
    }

    @Test
    fun aCommittedSessionStaysOpenUntilItIsAbandoned() {
        val apk = File(folder.root, "synthetic.apk").apply { writeBytes("synthetic apk".toByteArray()) }
        val id = installer.install(apk)
        assertEquals(listOf(id), installer.openSessions())

        installer.abandon(id)
        assertTrue(installer.openSessions().isEmpty())
        installer.abandon(id)
    }

    @Test
    fun aFailedWriteAbandonsItsSession() {
        val missing = File(folder.root, "missing.apk")
        assertThrows(IOException::class.java) { installer.install(missing) }
        assertTrue(platform.allSessions.isEmpty())
        assertTrue(installer.openSessions().isEmpty())
    }
}
