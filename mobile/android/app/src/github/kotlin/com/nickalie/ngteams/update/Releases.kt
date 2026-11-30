package com.nickalie.ngteams.update

import org.json.JSONException
import org.json.JSONObject

/** The newest published release; GitHub leaves drafts and prereleases out of it. */
const val LATEST_RELEASE_API = "https://api.github.com/repos/nickalie/ngteams/releases/latest"

/** Where the assets of a release download from: `<base>v<version>/<name>`. */
const val RELEASE_DOWNLOADS = "https://github.com/nickalie/ngteams/releases/download/"

/** The most bytes that the release description may have. */
const val METADATA_LIMIT = 2L * 1024 * 1024

/** The most bytes that `SHA256SUMS` may have: one line for each asset. */
const val CHECKSUMS_LIMIT = 64L * 1024

/** The most bytes that the APK may have. */
const val APK_LIMIT = 512L * 1024 * 1024

/** The APK of a newer release, and the checksums of that release. */
data class ReleaseApk(
    val version: ReleaseVersion,
    val name: String,
    val url: String,
    val size: Long,
    val checksumsUrl: String,
)

/**
 * The APK of the release in [json] (the latest release of GitHub) if that release is newer than [installed] and has
 * exactly one `ngteams-<version>-android.apk` and one `SHA256SUMS`, each at the download URL of the release and within
 * its size limit. A tag that is not a version (for example `web-engine-<key>`) is no release of the app.
 *
 * @throws JSONException when [json] is not a release.
 */
fun newerRelease(
    json: String,
    installed: ReleaseVersion,
): ReleaseApk? {
    val release = JSONObject(json)
    val tag = release.optString("tag_name")
    val version = ReleaseVersion.parse(tag.removePrefix("v")).takeIf { tag.startsWith("v") } ?: return null
    if (release.optBoolean("draft") || release.optBoolean("prerelease") || version <= installed) return null
    val assets = release.optJSONArray("assets") ?: return null
    val listed = (0 until assets.length()).map(assets::getJSONObject)

    fun find(
        name: String,
        limit: Long,
    ): JSONObject? =
        listed.singleOrNull { it.optString("name") == name }?.takeIf {
            it.optString("browser_download_url") == "${RELEASE_DOWNLOADS}v$version/$name" &&
                it.optLong("size") in 1..limit
        }
    val name = "ngteams-$version-android.apk"
    val apk = find(name, APK_LIMIT) ?: return null
    val sums = find("SHA256SUMS", CHECKSUMS_LIMIT) ?: return null
    return ReleaseApk(
        version = version,
        name = name,
        url = apk.getString("browser_download_url"),
        size = apk.getLong("size"),
        checksumsUrl = sums.getString("browser_download_url"),
    )
}
