package com.nickalie.ngteams.update

import android.content.Intent
import android.content.pm.PackageInstaller
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.cancel
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File
import java.io.IOException

/** The flow of the self-update over a fake GitHub with a synthetic release, a fake APK reader and a fake installer. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class SelfUpdateTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val name = "ngteams-0.1.0.2-android.apk"
    private val apkBytes = "synthetic apk".toByteArray()
    private val signer = "abc".toByteArray()
    private val certificate = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"

    private inner class FakeGitHub(
        var offline: Boolean = false,
    ) : UpdateHttp {
        val asked = mutableListOf<String>()

        /** The rate limit that each request to a URL here gets. */
        val limits = mutableMapOf<String, RateLimited>()

        override fun fetch(
            url: String,
            limit: Long,
        ): ByteArray {
            asked += url
            if (offline) throw IOException("offline")
            limits[url]?.let { throw it }
            return when (url) {
                LATEST_RELEASE_API -> {
                    release().toByteArray()
                }

                "${RELEASE_DOWNLOADS}v0.1.0.2/SHA256SUMS" -> {
                    "${ApkCheck.sha256(apkBytes.inputStream())}  $name\n".toByteArray()
                }

                else -> {
                    throw IOException("unknown $url")
                }
            }
        }

        override fun download(
            url: String,
            into: File,
            size: Long,
        ) {
            asked += url
            limits[url]?.let { throw it }
            into.writeBytes(apkBytes)
        }

        private fun asset(name: String) =
            JSONObject()
                .put("name", name)
                .put("browser_download_url", "${RELEASE_DOWNLOADS}v0.1.0.2/$name")
                .put("size", apkBytes.size)

        private fun release() =
            JSONObject()
                .put("tag_name", "v0.1.0.2")
                .put("assets", JSONArray(listOf(asset(name), asset("SHA256SUMS"))))
                .toString()
    }

    private val installed = mutableListOf<File>()
    private val abandoned = mutableListOf<Int>()
    private val launched = mutableListOf<Intent>()
    private val leftovers = mutableListOf<Int>()

    private val installer =
        object : ApkInstaller {
            override fun install(apk: File): Int {
                installed += apk
                return SESSION + installed.size - 1
            }

            override fun abandon(id: Int) {
                abandoned += id
            }

            override fun openSessions(): List<Int> = leftovers
        }

    private val dispatcher = UnconfinedTestDispatcher()

    private fun hold() = RetryHold(File(folder.root, "hold"), { dispatcher.scheduler.currentTime })

    private fun advance(ms: Long) {
        dispatcher.scheduler.advanceTimeBy(ms)
        dispatcher.scheduler.runCurrent()
    }

    private fun update(
        http: UpdateHttp,
        signers: List<ByteArray> = listOf(signer),
        hold: RetryHold = hold(),
        scope: CoroutineScope = TestScope(dispatcher),
    ): SelfUpdate {
        val app = InstalledApp("com.nickalie.ngteams", 1)
        val check = ApkCheck({ ApkFacts("com.nickalie.ngteams", 2, signers) }, app, certificate)
        val parts =
            UpdateParts(
                http = http,
                check = check,
                installer = installer,
                installed = requireNotNull(ReleaseVersion.parse("0.1.0.1")),
                downloads = File(folder.root, "update"),
                launch = { launched += it },
                hold = hold,
            )
        return SelfUpdate(scope, dispatcher, parts)
    }

    @Test
    fun aNewerReleaseIsOfferedOnceAndInstalledAfterItsChecks() {
        val github = FakeGitHub()
        val update = update(github)
        update.check()
        update.check()
        assertEquals(UpdateState.Available("0.1.0.2"), update.state.value)
        assertEquals(1, github.asked.count { it == LATEST_RELEASE_API })

        update.install()
        assertEquals(UpdateState.Working("0.1.0.2"), update.state.value)
        assertEquals(listOf(name), installed.map(File::getName))

        val confirm = Intent("confirm")
        update.installResult(SESSION, InstallResult.NeedsYou(confirm))
        assertEquals(UpdateState.Confirm("0.1.0.2"), update.state.value)
        assertEquals(listOf(confirm), launched)
        update.installResult(SESSION, InstallResult.Done)
        assertEquals(UpdateState.Idle, update.state.value)
        assertTrue(abandoned.isEmpty())
    }

    @Test
    fun aConfirmationThatDidNotShowOpensAgainOrCancels() {
        val update = update(FakeGitHub())
        update.confirm()
        update.check()
        update.install()
        update.confirm()
        assertTrue(launched.isEmpty())

        val confirm = Intent("confirm")
        update.installResult(SESSION, InstallResult.NeedsYou(confirm))
        update.confirm()
        assertEquals(listOf(confirm, confirm), launched)

        update.dismiss()
        assertEquals(UpdateState.Available("0.1.0.2"), update.state.value)
        assertEquals(listOf(SESSION), abandoned)
        update.installResult(SESSION, InstallResult.Aborted)
        assertEquals(UpdateState.Available("0.1.0.2"), update.state.value)
        update.confirm()
        assertEquals(2, launched.size)
    }

    @Test
    fun aLateResultOfACancelledSessionDoesNotEndTheNextInstall() {
        val update = update(FakeGitHub())
        update.check()
        update.install()
        update.installResult(SESSION, InstallResult.NeedsYou(Intent("confirm")))
        update.dismiss()
        update.install()
        assertEquals(UpdateState.Working("0.1.0.2"), update.state.value)

        update.installResult(SESSION, InstallResult.Aborted)
        assertEquals(UpdateState.Working("0.1.0.2"), update.state.value)
        val next = Intent("next")
        update.installResult(SESSION + 1, InstallResult.NeedsYou(next))
        assertEquals(UpdateState.Confirm("0.1.0.2"), update.state.value)
        assertEquals(next, launched.last())
    }

    @Test
    fun theCheckAbandonsTheSessionsOfAnEarlierProcess() {
        leftovers += listOf(LEFTOVER, LEFTOVER + 1)
        val update = update(FakeGitHub())
        update.check()
        assertEquals(listOf(LEFTOVER, LEFTOVER + 1), abandoned)

        update.install()
        update.installResult(LEFTOVER, InstallResult.Aborted)
        assertEquals(UpdateState.Working("0.1.0.2"), update.state.value)
    }

    @Test
    fun anApkWithAnotherKeyNeverReachesTheInstaller() {
        val update = update(FakeGitHub(), signers = listOf("def".toByteArray()))
        update.check()
        update.install()
        assertEquals(UpdateState.Failed("0.1.0.2", "the APK is not signed with the ngteams key"), update.state.value)
        assertTrue(installed.isEmpty())
        assertFalse(File(folder.root, "update").exists())
        update.dismiss()
        assertEquals(UpdateState.Idle, update.state.value)
    }

    @Test
    fun aCheckThatCannotReachGitHubShowsNothing() {
        val update = update(FakeGitHub(offline = true))
        update.check()
        assertEquals(UpdateState.Idle, update.state.value)
        update.install()
        assertEquals(UpdateState.Idle, update.state.value)
    }

    @Test
    fun aCancelledOrRefusedInstallGoesBackOrSaysWhy() {
        val update = update(FakeGitHub())
        update.check()
        update.install()
        update.installResult(SESSION, InstallResult.Aborted)
        assertEquals(UpdateState.Available("0.1.0.2"), update.state.value)
        update.install()
        update.installResult(SESSION, InstallResult.Failed("INSTALL_FAILED_UPDATE_INCOMPATIBLE"))
        assertEquals(UpdateState.Failed("0.1.0.2", "INSTALL_FAILED_UPDATE_INCOMPATIBLE"), update.state.value)
    }

    @Test
    fun theInstallerStatusBroadcastIsRead() {
        val status = { code: Int -> Intent(ACTION_INSTALL_STATUS).putExtra(PackageInstaller.EXTRA_STATUS, code) }
        assertEquals(InstallResult.Done, installResult(status(PackageInstaller.STATUS_SUCCESS)))
        assertEquals(InstallResult.Aborted, installResult(status(PackageInstaller.STATUS_FAILURE_ABORTED)))
        assertEquals(InstallResult.Failed(null), installResult(status(PackageInstaller.STATUS_FAILURE)))
        assertEquals(InstallResult.Failed(null), installResult(status(PackageInstaller.STATUS_PENDING_USER_ACTION)))
        assertEquals(null, installResult(Intent("other")))
    }

    @Test
    fun aRateLimitedCheckShowsNothingAndWaitsForGitHubThenDoublesTheDelay() {
        val github = FakeGitHub()
        github.limits[LATEST_RELEASE_API] = RateLimited(120_000)
        val update = update(github)
        update.check()
        assertEquals(UpdateState.Idle, update.state.value)
        var asked = 1
        for (delay in listOf(150_000L, 300_000, 600_000, 1_200_000, 2_400_000, 3_600_000, 3_600_000)) {
            advance(delay - 1)
            assertEquals("nothing before $delay ms", asked, github.asked.size)
            advance(1)
            asked += 1
            assertEquals("one check after $delay ms", asked, github.asked.size)
        }
        assertEquals(UpdateState.Idle, update.state.value)
        github.limits.clear()
        advance(3_600_000)
        assertEquals(UpdateState.Available("0.1.0.2"), update.state.value)
        assertEquals(asked + 1, github.asked.size)
        advance(10 * 3_600_000)
        assertEquals("no check after one that succeeds", asked + 1, github.asked.size)
    }

    @Test
    fun aHoldThatCannotBeWrittenStillDelaysTheNextCheck() {
        val github = FakeGitHub()
        github.limits[LATEST_RELEASE_API] = RateLimited(120_000)
        // a folder in place of the hold file: its write fails
        val update = update(github, hold = RetryHold(folder.root) { dispatcher.scheduler.currentTime })
        update.check()
        assertEquals(1, github.asked.size)
        advance(149_999)
        assertEquals("nothing before GitHub's wait and the margin", 1, github.asked.size)
        advance(1)
        assertEquals(2, github.asked.size)
    }

    @Test
    fun aHoldOfAnEarlierProcessDelaysTheFirstCheck() {
        hold().hold(90_000)
        val github = FakeGitHub()
        val update = update(github)
        update.check()
        assertTrue(github.asked.isEmpty())
        advance(89_999)
        assertTrue(github.asked.isEmpty())
        advance(1)
        assertEquals(UpdateState.Available("0.1.0.2"), update.state.value)
    }

    @Test
    fun aRateLimitedDownloadShowsNothingAndOffersTheUpdateAgainAfterTheWait() {
        val github = FakeGitHub()
        val sums = "${RELEASE_DOWNLOADS}v0.1.0.2/SHA256SUMS"
        val apk = "${RELEASE_DOWNLOADS}v0.1.0.2/$name"
        for (limited in listOf(sums, apk)) {
            installed.clear()
            github.asked.clear()
            github.limits[limited] = RateLimited(null)
            val update = update(github)
            update.check()
            update.install()
            assertEquals(limited, UpdateState.Idle, update.state.value)
            assertFalse(File(folder.root, "update").exists())
            update.install()
            advance(NO_WAIT_GIVEN_MS + RETRY_MARGIN_MS - 1)
            assertEquals(limited, listOf(LATEST_RELEASE_API), github.asked.filter { it == LATEST_RELEASE_API })
            github.limits.clear()
            advance(1)
            assertEquals(limited, UpdateState.Available("0.1.0.2"), update.state.value)
            update.install()
            assertEquals(listOf(name), installed.map(File::getName))
        }
    }

    @Test
    fun aDownloadThatStaysRateLimitedDoublesTheDelay() {
        val github = FakeGitHub()
        github.limits["${RELEASE_DOWNLOADS}v0.1.0.2/$name"] = RateLimited(null)
        val update = update(github)
        update.check()
        var checks = 1
        // the check before each download finds the release: that does not end the limits in a row
        for (delay in listOf(NO_WAIT_GIVEN_MS + RETRY_MARGIN_MS, 2 * (NO_WAIT_GIVEN_MS + RETRY_MARGIN_MS))) {
            update.install()
            advance(delay - 1)
            assertEquals("nothing before $delay ms", checks, github.asked.count { it == LATEST_RELEASE_API })
            advance(1)
            checks += 1
            assertEquals("a check at $delay ms", checks, github.asked.count { it == LATEST_RELEASE_API })
            assertEquals(UpdateState.Available("0.1.0.2"), update.state.value)
        }
    }

    @Test
    fun aRateLimitOfAnEarlierProcessHoldsTheChecksOfTheNextOneBack() {
        val before = FakeGitHub()
        before.limits[LATEST_RELEASE_API] = RateLimited(600_000)
        val earlier = TestScope(dispatcher)
        update(before, scope = earlier).check()
        assertEquals(listOf(LATEST_RELEASE_API), before.asked)
        assertTrue(File(folder.root, "hold").exists())
        earlier.cancel()

        // the app restarts: a new process reads the same hold file
        val after = FakeGitHub()
        val update = update(after)
        update.check()
        assertTrue(after.asked.isEmpty())
        advance(629_999)
        assertTrue("no request before GitHub's wait", after.asked.isEmpty())
        assertEquals(UpdateState.Idle, update.state.value)
        advance(1)
        assertEquals(listOf(LATEST_RELEASE_API), after.asked)
        assertEquals(UpdateState.Available("0.1.0.2"), update.state.value)
        assertEquals("the earlier process stopped", listOf(LATEST_RELEASE_API), before.asked)
    }

    private companion object {
        const val SESSION = 7
        const val LEFTOVER = 3
    }
}
