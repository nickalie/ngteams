package com.nickalie.ngteams.update

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import androidx.core.content.IntentCompat
import java.io.File

/** Gives a checked APK to the platform installer. */
interface ApkInstaller {
    /** Starts the install of [apk] and returns the id of its session; [InstallResultReceiver] gets the result. */
    fun install(apk: File): Int

    /**
     * Abandons the open install session [id], which waits for the user or was left by an earlier process. A finished
     * session is ignored.
     */
    fun abandon(id: Int)

    /** The ids of the install sessions of this app that are still open, also from an earlier process. */
    fun openSessions(): List<Int>
}

/** What the platform installer said about an install. */
sealed interface InstallResult {
    /** The user must confirm the install in [confirm]. */
    data class NeedsYou(
        val confirm: Intent,
    ) : InstallResult

    /** The user cancelled. */
    data object Aborted : InstallResult

    /** The install failed with the [message] of the platform. */
    data class Failed(
        val message: String?,
    ) : InstallResult

    /** The update is installed. */
    data object Done : InstallResult
}

/** [ApkInstaller] over a [PackageInstaller] session, which sends its status to [InstallResultReceiver]. */
class SessionInstaller(
    context: Context,
) : ApkInstaller {
    private val context = context.applicationContext

    override fun install(apk: File): Int {
        val installer = context.packageManager.packageInstaller
        val params =
            PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
                setAppPackageName(context.packageName)
                setSize(apk.length())
            }
        val id = installer.createSession(params)
        var committed = false
        try {
            write(installer, id, apk)
            committed = true
        } finally {
            if (!committed) installer.abandonSession(id)
        }
        return id
    }

    override fun abandon(id: Int) {
        try {
            context.packageManager.packageInstaller.abandonSession(id)
        } catch (_: SecurityException) {
            // the session is already finished or gone
        }
    }

    override fun openSessions(): List<Int> =
        context.packageManager.packageInstaller.mySessions
            .map { it.sessionId }

    private fun write(
        installer: PackageInstaller,
        id: Int,
        apk: File,
    ) {
        installer.openSession(id).use { session ->
            apk.inputStream().use { input ->
                session.openWrite("base.apk", 0, apk.length()).use { output ->
                    input.copyTo(output)
                    session.fsync(output)
                }
            }
            // the installer writes the status into the intent, so it must be mutable
            val flags =
                PendingIntent.FLAG_UPDATE_CURRENT or
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
            val status =
                PendingIntent.getBroadcast(
                    context,
                    id,
                    Intent(context, InstallResultReceiver::class.java).setAction(ACTION_INSTALL_STATUS),
                    flags,
                )
            session.commit(status.intentSender)
        }
    }
}

/** The session id of a status broadcast that has none. */
const val NO_SESSION = -1

/** The action of the status broadcasts of the installer. */
const val ACTION_INSTALL_STATUS = "com.nickalie.ngteams.INSTALL_STATUS"

/** The [InstallResult] in a status broadcast of the platform installer; null for another intent. */
fun installResult(intent: Intent?): InstallResult? {
    if (intent?.action != ACTION_INSTALL_STATUS) return null
    val message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
    return when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
        PackageInstaller.STATUS_PENDING_USER_ACTION -> {
            IntentCompat
                .getParcelableExtra(intent, Intent.EXTRA_INTENT, Intent::class.java)
                ?.let(InstallResult::NeedsYou)
                ?: InstallResult.Failed(message)
        }

        PackageInstaller.STATUS_SUCCESS -> {
            InstallResult.Done
        }

        PackageInstaller.STATUS_FAILURE_ABORTED -> {
            InstallResult.Aborted
        }

        else -> {
            InstallResult.Failed(message)
        }
    }
}

/** Gets the results of the platform installer and gives them to the [SelfUpdate] of the process. */
class InstallResultReceiver : BroadcastReceiver() {
    override fun onReceive(
        context: Context,
        intent: Intent,
    ) {
        val result = installResult(intent) ?: return
        val id = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, NO_SESSION)
        SelfUpdates.current()?.installResult(id, result)
    }
}
