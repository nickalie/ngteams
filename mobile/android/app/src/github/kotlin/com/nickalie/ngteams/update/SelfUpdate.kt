package com.nickalie.ngteams.update

import android.content.Intent
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONException
import java.io.File
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap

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
    /** Holds requests to GitHub back after its rate limit, also across processes. */
    val hold: RetryHold,
)

/**
 * The self-update of the `github` build from the GitHub releases. A check reads the latest release ([newerRelease]).
 * If the check cannot read it, nothing shows: the next start tries again. After a rate limit of GitHub ([RateLimited])
 * of the check or of a download, nothing shows and no request goes to GitHub before the delay ([retryDelayMs]); then
 * the check runs again. Install downloads `SHA256SUMS` and the
 * APK, checks them ([ApkCheck]) and gives the APK to the platform installer. State changes run on [scope], the
 * network and the files on [io]. The check also abandons the install sessions that an earlier process left open, and
 * the results of each abandoned session are ignored.
 */
class SelfUpdate(
    private val scope: CoroutineScope,
    private val io: CoroutineDispatcher,
    private val parts: UpdateParts,
) : AppUpdate {
    private val current = MutableStateFlow<UpdateState>(UpdateState.Idle)
    private var checked = false
    private var release: ReleaseApk? = null
    private var deferrals = 0

    @Volatile private var session: Int? = null
    private var confirmation: Intent? = null
    private val abandoned: MutableSet<Int> = ConcurrentHashMap.newKeySet()

    override val state: StateFlow<UpdateState> = current.asStateFlow()

    override fun check() {
        if (checked) return
        checked = true
        scope.launch {
            try {
                withContext(io) { parts.installer.openSessions().forEach(::abandon) }
            } catch (_: IOException) {
                return@launch
            }
            checkWhenFree()
        }
    }

    /** Checks once the hold and [leastMs] are over; [leastMs] also holds when the hold file cannot be written. */
    private suspend fun checkWhenFree(leastMs: Long = 0) {
        val remaining = maxOf(withContext(io) { parts.hold.remainingMs() }, leastMs)
        if (remaining > 0) delay(remaining)
        val found =
            try {
                withContext(io) {
                    val json = parts.http.fetch(LATEST_RELEASE_API, METADATA_LIMIT).decodeToString()
                    newerRelease(json, parts.installed)
                }
            } catch (limited: RateLimited) {
                defer(limited)
                return
            } catch (_: IOException) {
                null
            } catch (_: JSONException) {
                null
            }
        // a release found goes on to its download: only the download's result ends the limits in a row
        if (found == null) deferrals = 0
        release = found
        if (found != null && current.value == UpdateState.Idle) {
            current.value = UpdateState.Available(found.version.toString())
        }
    }

    /** Holds requests back for the delay of [limited], then checks again. */
    private suspend fun defer(limited: RateLimited) {
        val delay = retryDelayMs(limited.waitMs, deferrals)
        deferrals += 1
        withContext(io) { parts.hold.hold(delay) }
        scope.launch { checkWhenFree(delay) }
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
                    deferrals = 0
                    return@launch
                } catch (limited: RateLimited) {
                    withContext(io) { parts.downloads.deleteRecursively() }
                    release = null
                    current.value = UpdateState.Idle
                    defer(limited)
                    return@launch
                } catch (error: ApkRefused) {
                    error.message
                } catch (error: IOException) {
                    error.message
                } catch (error: SecurityException) {
                    error.message
                }
            deferrals = 0
            withContext(io) { parts.downloads.deleteRecursively() }
            current.value = UpdateState.Failed(version, reason ?: "unknown error")
        }
    }

    override fun confirm() {
        if (current.value !is UpdateState.Confirm) return
        confirmation?.let(parts.launch)
    }

    override fun dismiss() {
        when (val now = current.value) {
            is UpdateState.Available, is UpdateState.Failed -> {
                current.value = UpdateState.Idle
            }

            is UpdateState.Confirm -> {
                session?.let(::abandon)
                finishInstall()
                current.value = UpdateState.Available(now.version)
            }

            is UpdateState.Idle, is UpdateState.Working -> {}
        }
    }

    /** What the platform installer said about the install session [id]. */
    fun installResult(
        id: Int,
        result: InstallResult,
    ) {
        // a late result of an abandoned session must not end the install that follows it
        if (id in abandoned) return
        val version =
            when (val now = current.value) {
                is UpdateState.Working -> now.version
                is UpdateState.Confirm -> now.version
                else -> return
            }
        when (result) {
            is InstallResult.NeedsYou -> {
                // the launch can fail silently while the app is in the background: the dialog can launch it again
                confirmation = result.confirm
                current.value = UpdateState.Confirm(version)
                parts.launch(result.confirm)
            }

            InstallResult.Aborted -> {
                finishInstall()
                current.value = UpdateState.Available(version)
            }

            is InstallResult.Failed -> {
                finishInstall()
                current.value = UpdateState.Failed(version, result.message ?: "the installer refused it")
            }

            InstallResult.Done -> {
                finishInstall()
                current.value = UpdateState.Idle
            }
        }
    }

    private fun abandon(id: Int) {
        abandoned += id
        parts.installer.abandon(id)
    }

    private fun finishInstall() {
        session = null
        confirmation = null
    }

    private fun fetchCheckInstall(target: ReleaseApk) {
        val dir = parts.downloads
        dir.deleteRecursively()
        if (!dir.mkdirs()) throw IOException("cannot make ${dir.path}")
        val checksums = parts.http.fetch(target.checksumsUrl, CHECKSUMS_LIMIT).decodeToString()
        val apk = File(dir, target.name)
        parts.http.download(target.url, apk, target.size)
        parts.check.verify(apk, target.name, checksums)
        session = parts.installer.install(apk)
    }
}
