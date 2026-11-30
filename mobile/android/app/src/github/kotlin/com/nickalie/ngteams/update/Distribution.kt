package com.nickalie.ngteams.update

import android.content.Context
import android.content.Intent
import androidx.core.content.pm.PackageInfoCompat
import com.nickalie.ngteams.BuildConfig
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import java.io.File

/**
 * The self-update of the `github` build, one for each process. It is off (null) while the repository commits no APK
 * certificate (the placeholder of packaging/android/apk-certificate.sha256), and in a build that is not a release
 * (its version name is not `0.1.0.<run>`).
 */
fun appUpdate(context: Context): AppUpdate? = SelfUpdates.get(context)

/** Holds the [SelfUpdate] of the process, for the activity and for [InstallResultReceiver]. */
object SelfUpdates {
    @Volatile private var instance: SelfUpdate? = null

    /** The self-update of the process, if one was made. */
    fun current(): SelfUpdate? = instance

    /** The self-update of the process; makes it on the first call. */
    @Synchronized
    fun get(context: Context): SelfUpdate? {
        instance?.let { return it }
        val app = context.applicationContext
        val certificate = BuildConfig.APK_CERTIFICATE_SHA256
        val info = app.packageManager.getPackageInfo(app.packageName, 0)
        val version = info.versionName?.let(ReleaseVersion::parse)
        if (certificate.isEmpty() || version == null) return null
        val installed = InstalledApp(app.packageName, PackageInfoCompat.getLongVersionCode(info))
        val parts =
            UpdateParts(
                http = UrlConnectionHttp("ngteams-android/$version"),
                check = ApkCheck(PackageApkReader(app), installed, certificate),
                installer = SessionInstaller(app),
                installed = version,
                downloads = File(app.cacheDir, "update"),
                launch = { app.startActivity(Intent(it).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) },
                hold = RetryHold(File(app.filesDir, "update-not-before"), System::currentTimeMillis),
            )
        return SelfUpdate(MainScope(), Dispatchers.IO, parts).also { instance = it }
    }
}
