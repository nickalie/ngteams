package com.nickalie.ngteams.update

import android.content.Intent
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONException
import java.io.File
import java.io.IOException

/** What the self-update uses: the network, the APK check, the installer, and where the APK downloads to. */
class UpdateParts(
    val http: UpdateHttp,
    val check: ApkCheck,
    val installer: ApkInstaller,
    val installed: ReleaseVersion,
    /** Emptied before each download and after a failure. */
    val downloads: File,
    /** Shows the confirmation of the platform installer. */
    val launch: (Intent) -> Unit,
)

/**
 * The self-update of the `github` build from the GitHub releases. A check reads the latest release ([newerRelease]).
 * If the check cannot read it, nothing shows: the next start tries again. Install downloads `SHA256SUMS` and the
 * APK, checks them ([ApkCheck]) and gives the APK to the platform installer. State changes run on [scope], the
 * network and the files on [io].
 */
class SelfUpdate(
    private val scope: CoroutineScope,
    private val io: CoroutineDispatcher,
    private val parts: UpdateParts,
) : AppUpdate {
    private val current = MutableStateFlow<UpdateState>(UpdateState.Idle)
    private var checked = false
    private var release: ReleaseApk? = null

    override val state: StateFlow<UpdateState> = current.asStateFlow()

    override fun check() {
        if (checked) return
        checked = true
        scope.launch {
            val found =
                try {
                    withContext(io) {
                        val json = parts.http.fetch(LATEST_RELEASE_API, METADATA_LIMIT).decodeToString()
                        newerRelease(json, parts.installed)
                    }
                } catch (_: IOException) {
                    null
                } catch (_: JSONException) {
                    null
                }
            release = found
            if (found != null && current.value == UpdateState.Idle) {
                current.value = UpdateState.Available(found.version.toString())
            }
        }
    }

    override fun install() {
        val target = release ?: return
        if (current.value !is UpdateState.Available) return
        val version = target.version.toString()
        current.value = UpdateState.Working(version)
        scope.launch {
            val reason =
                try {
                    withContext(io) { fetchCheckInstall(target) }
                    return@launch
                } catch (error: ApkRefused) {
                    error.message
                } catch (error: IOException) {
                    error.message
                } catch (error: SecurityException) {
                    error.message
                }
            withContext(io) { parts.downloads.deleteRecursively() }
            current.value = UpdateState.Failed(version, reason ?: "unknown error")
        }
    }

    override fun dismiss() {
        when (current.value) {
            is UpdateState.Available, is UpdateState.Failed -> current.value = UpdateState.Idle
            else -> Unit
        }
    }

    /** What the platform installer said about the install. */
    fun installResult(result: InstallResult) {
        val version = (current.value as? UpdateState.Working)?.version ?: return
        when (result) {
            is InstallResult.NeedsYou -> {
                parts.launch(result.confirm)
            }

            InstallResult.Aborted -> {
                current.value = UpdateState.Available(version)
            }

            is InstallResult.Failed -> {
                current.value = UpdateState.Failed(version, result.message ?: "the installer refused it")
            }

            InstallResult.Done -> {
                current.value = UpdateState.Idle
            }
        }
    }

    private fun fetchCheckInstall(target: ReleaseApk) {
        val dir = parts.downloads
        dir.deleteRecursively()
        if (!dir.mkdirs()) throw IOException("cannot make ${dir.path}")
        val checksums = parts.http.fetch(target.checksumsUrl, CHECKSUMS_LIMIT).decodeToString()
        val apk = File(dir, target.name)
        parts.http.download(target.url, apk, target.size)
        parts.check.verify(apk, target.name, checksums)
        parts.installer.install(apk)
    }
}
