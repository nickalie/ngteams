package com.nickalie.ngteams.update

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import com.nickalie.ngteams.BuildConfig
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File
import java.io.IOException

/**
 * What the phone user sees when a release is not safe to install: the real [SelfUpdate] and [UpdatePrompt] over a
 * fake GitHub with synthetic releases, a fake APK reader and a fake installer.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class UpdateRefusalTest {
    @get:Rule
    val compose = createComposeRule()

    @get:Rule
    val folder = TemporaryFolder()

    private val version = "0.1.0.2"
    private val name = "ngteams-$version-android.apk"
    private val apkBytes = "synthetic apk".toByteArray()

    // SHA-256 of the bytes "abc" (FIPS 180-2 test vector), as the certificate of the synthetic signer
    private val signer = "abc".toByteArray()
    private val certificate = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    private val good = ApkFacts("com.nickalie.ngteams", 2, listOf(signer))

    private class Release(
        val tag: String = "v0.1.0.2",
        val assets: List<String> = listOf("ngteams-0.1.0.2-android.apk", "SHA256SUMS"),
        val sums: String? = null,
    )

    private inner class FakeGitHub(
        private val release: Release,
    ) : UpdateHttp {
        val asked = mutableListOf<String>()

        override fun fetch(
            url: String,
            limit: Long,
        ): ByteArray {
            asked += url
            return when (url) {
                LATEST_RELEASE_API -> releaseJson().toByteArray()
                "${RELEASE_DOWNLOADS}v$version/SHA256SUMS" -> sums().toByteArray()
                else -> throw IOException("unknown $url")
            }
        }

        override fun download(
            url: String,
            into: File,
            size: Long,
        ) {
            asked += url
            into.writeBytes(apkBytes)
        }

        private fun sums() = release.sums ?: "${ApkCheck.sha256(apkBytes.inputStream())}  $name\n"

        private fun releaseJson(): String {
            val version = release.tag.removePrefix("v")
            val assets =
                release.assets.map {
                    JSONObject()
                        .put("name", it)
                        .put("browser_download_url", "${RELEASE_DOWNLOADS}v$version/$it")
                        .put("size", apkBytes.size)
                }
            return JSONObject().put("tag_name", release.tag).put("assets", JSONArray(assets)).toString()
        }
    }

    private val installed = mutableListOf<File>()

    private val installer =
        object : ApkInstaller {
            override fun install(apk: File): Int {
                installed += apk
                return 1
            }

            override fun abandon(id: Int) = Unit

            override fun openSessions(): List<Int> = emptyList()
        }

    private fun downloads() = File(folder.root, "update")

    private fun update(
        github: FakeGitHub,
        facts: ApkFacts?,
    ): SelfUpdate {
        val dispatcher = UnconfinedTestDispatcher()
        val app = InstalledApp("com.nickalie.ngteams", 1)
        val parts =
            UpdateParts(
                http = github,
                check = ApkCheck({ facts }, app, certificate),
                installer = installer,
                installed = requireNotNull(ReleaseVersion.parse("0.1.0.1")),
                downloads = downloads(),
                launch = {},
                hold = RetryHold(File(folder.root, "hold"), { dispatcher.scheduler.currentTime }),
            )
        return SelfUpdate(TestScope(dispatcher), dispatcher, parts)
    }

    /** The user taps Update on the offer; returns the update for more checks. */
    private fun tapUpdate(
        release: Release = Release(),
        facts: ApkFacts? = good,
    ): SelfUpdate {
        val update = update(FakeGitHub(release), facts)
        update.check()
        compose.setContent { UpdatePrompt(update) }
        compose.onNodeWithText("ngteams $version is available. Do you want to install it now?").assertIsDisplayed()
        compose.onNodeWithText("Update").performClick()
        compose.waitForIdle()
        return update
    }

    private fun assertRefused(
        reason: String,
        release: Release = Release(),
        facts: ApkFacts? = good,
    ) {
        val update = tapUpdate(release, facts)
        assertEquals(UpdateState.Failed(version, reason), update.state.value)
        compose.onNodeWithText("Update failed").assertIsDisplayed()
        compose.onNodeWithText("ngteams $version was not installed: $reason").assertIsDisplayed()
        assertTrue("a refused APK reached the installer", installed.isEmpty())
        assertFalse("a refused APK stayed on the phone", downloads().exists())
        compose.onNodeWithText("OK").performClick()
        compose.onNodeWithText("Update failed").assertDoesNotExist()
        assertEquals(UpdateState.Idle, update.state.value)
    }

    @Test
    fun aGoodReleaseReachesTheInstaller() {
        val update = tapUpdate()
        assertEquals(UpdateState.Working(version), update.state.value)
        compose.onNodeWithText("Downloading and checking ngteams $version…").assertIsDisplayed()
        assertEquals(listOf(name), installed.map(File::getName))
    }

    @Test
    fun aBadChecksumIsRefused() =
        assertRefused("the download does not match SHA256SUMS", Release(sums = "${"0".repeat(64)}  $name\n"))

    @Test
    fun checksumsWithoutTheApkAreRefused() =
        assertRefused(
            "SHA256SUMS of the release does not list $name",
            Release(sums = "${"0".repeat(64)}  ngteams-$version-linux-x86_64.tar.gz\n"),
        )

    @Test
    fun anotherPackageIsRefused() =
        assertRefused("the APK is not ngteams", facts = ApkFacts("com.example.other", 2, listOf(signer)))

    @Test
    fun aLowerVersionCodeIsRefused() =
        assertRefused("the APK is not newer than this app", facts = ApkFacts("com.nickalie.ngteams", 0, listOf(signer)))

    @Test
    fun theSameVersionCodeIsRefused() =
        assertRefused("the APK is not newer than this app", facts = ApkFacts("com.nickalie.ngteams", 1, listOf(signer)))

    @Test
    fun aSecondSignerIsRefused() =
        assertRefused(
            "the APK is not signed with the ngteams key",
            facts = ApkFacts("com.nickalie.ngteams", 2, listOf(signer, "def".toByteArray())),
        )

    @Test
    fun aWrongCertificateIsRefused() =
        assertRefused(
            "the APK is not signed with the ngteams key",
            facts = ApkFacts("com.nickalie.ngteams", 2, listOf("def".toByteArray())),
        )

    @Test
    fun aFileThatIsNotAnApkIsRefused() = assertRefused("the download is not an APK", facts = null)

    private fun assertNoOffer(release: Release) {
        val github = FakeGitHub(release)
        val update = update(github, good)
        update.check()
        compose.setContent { UpdatePrompt(update) }
        compose.onNodeWithText("Update available").assertDoesNotExist()
        assertEquals(UpdateState.Idle, update.state.value)
        update.install()
        assertEquals(listOf(LATEST_RELEASE_API), github.asked)
        assertTrue(installed.isEmpty())
    }

    @Test
    fun theSameVersionIsNotOffered() =
        assertNoOffer(Release(tag = "v0.1.0.1", assets = listOf("ngteams-0.1.0.1-android.apk", "SHA256SUMS")))

    @Test
    fun anOlderVersionIsNotOffered() =
        assertNoOffer(Release(tag = "v0.1.0.0", assets = listOf("ngteams-0.1.0.0-android.apk", "SHA256SUMS")))

    @Test
    fun aReleaseWithoutTheApkIsNotOffered() = assertNoOffer(Release(assets = listOf("SHA256SUMS")))

    @Test
    fun aReleaseWithoutChecksumsIsNotOffered() = assertNoOffer(Release(assets = listOf(name)))

    // the test build has the version name 0.1.0, not a release version, and while no key exists, no certificate
    @Test
    fun aBuildThatIsNotAReleaseOrHasNoKeyHasNoSelfUpdate() {
        assertTrue(BuildConfig.APK_CERTIFICATE_SHA256.isEmpty() || BuildConfig.VERSION_NAME == "0.1.0")
        assertNull(appUpdate(ApplicationProvider.getApplicationContext()))
    }
}
