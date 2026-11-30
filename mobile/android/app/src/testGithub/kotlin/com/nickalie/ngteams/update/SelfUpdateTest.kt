package com.nickalie.ngteams.update

import android.content.Intent
import android.content.pm.PackageInstaller
import kotlinx.coroutines.ExperimentalCoroutinesApi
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

        override fun fetch(
            url: String,
            limit: Long,
        ): ByteArray {
            asked += url
            if (offline) throw IOException("offline")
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

    private fun update(
        http: UpdateHttp,
        signers: List<ByteArray> = listOf(signer),
    ): SelfUpdate {
        val dispatcher = UnconfinedTestDispatcher()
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
            )
        return SelfUpdate(TestScope(dispatcher), dispatcher, parts)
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

    private companion object {
        const val SESSION = 7
        const val LEFTOVER = 3
    }
}
