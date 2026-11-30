package com.nickalie.ngteams.update

import android.content.Context
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import androidx.core.content.pm.PackageInfoCompat
import java.io.File
import java.io.InputStream
import java.security.MessageDigest

/** What the update needs to know of an APK: its package, its version code and the certificates of its signers. */
class ApkFacts(
    val packageName: String,
    val versionCode: Long,
    val signers: List<ByteArray>,
)

/** Reads the [ApkFacts] of a downloaded APK; null when it is not an APK that the platform can read. */
fun interface ApkReader {
    fun read(apk: File): ApkFacts?
}

/** [ApkReader] over the [PackageManager]. */
class PackageApkReader(
    context: Context,
) : ApkReader {
    private val packageManager = context.applicationContext.packageManager

    override fun read(apk: File): ApkFacts? =
        packageManager.getPackageArchiveInfo(apk.path, PackageManager.GET_SIGNING_CERTIFICATES)?.let(::facts)

    private fun facts(info: PackageInfo): ApkFacts {
        val signers =
            info.signingInfo
                ?.apkContentsSigners
                .orEmpty()
                .map { it.toByteArray() }
        return ApkFacts(info.packageName, PackageInfoCompat.getLongVersionCode(info), signers)
    }
}

/** The installed app, as the check of an update compares it. */
class InstalledApp(
    val packageName: String,
    val versionCode: Long,
)

/** A downloaded APK that does not go to the platform installer, and why. */
class ApkRefused(
    reason: String,
) : Exception(reason)

/**
 * Checks a downloaded APK before the platform installer gets it: the APK has the checksum that the `SHA256SUMS` of
 * its release gives, it is this app with a higher version code, and its one signer certificate has the SHA-256 that
 * the repository commits (packaging/android/apk-certificate.sha256).
 */
class ApkCheck(
    private val reader: ApkReader,
    private val installed: InstalledApp,
    private val certificate: String,
) {
    /** @throws ApkRefused with the reason. */
    fun verify(
        apk: File,
        name: String,
        checksums: String,
    ) {
        val expected = checksumOf(checksums, name) ?: throw ApkRefused("SHA256SUMS of the release does not list $name")
        if (apk.inputStream().use(::sha256) != expected) throw ApkRefused("the download does not match SHA256SUMS")
        val facts = reader.read(apk) ?: throw ApkRefused("the download is not an APK")
        if (facts.packageName != installed.packageName) throw ApkRefused("the APK is not ngteams")
        if (facts.versionCode <= installed.versionCode) throw ApkRefused("the APK is not newer than this app")
        if (!signedBy(facts.signers, certificate)) throw ApkRefused("the APK is not signed with the ngteams key")
    }

    companion object {
        private val DIGEST = Regex("[0-9a-f]{64}")

        /** True when [signers] is one certificate whose SHA-256 is [certificate] (lowercase hex). */
        fun signedBy(
            signers: List<ByteArray>,
            certificate: String,
        ): Boolean =
            DIGEST.matches(certificate) &&
                signers.size == 1 &&
                sha256(signers.single().inputStream()) == certificate

        /** The checksum that a `sha256sum` list gives for [name], or null. */
        fun checksumOf(
            checksums: String,
            name: String,
        ): String? =
            checksums
                .lineSequence()
                .map { it.trim().split(Regex("\\s+"), limit = 2) }
                .filter { it.size == 2 && it[1].removePrefix("*") == name && DIGEST.matches(it[0]) }
                .map { it[0] }
                .singleOrNull()

        /** The SHA-256 of [input] in lowercase hex. */
        fun sha256(input: InputStream): String {
            val digest = MessageDigest.getInstance("SHA-256")
            val buffer = ByteArray(BUFFER)
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                digest.update(buffer, 0, read)
            }
            return digest.digest().joinToString("") { "%02x".format(it) }
        }

        private const val BUFFER = 64 * 1024
    }
}
