package com.nickalie.ngteams.update

import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Synthetic release descriptions in the shape of the GitHub API. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class ReleasesTest {
    private val installed = requireNotNull(ReleaseVersion.parse("0.1.0.100"))

    private fun asset(
        name: String,
        tag: String = "v0.1.0.101",
        size: Long = 1000,
    ) = JSONObject()
        .put("name", name)
        .put("browser_download_url", "${RELEASE_DOWNLOADS}$tag/$name")
        .put("size", size)

    private fun release(
        tag: String = "v0.1.0.101",
        assets: List<JSONObject> = listOf(asset("ngteams-0.1.0.101-android.apk"), asset("SHA256SUMS")),
        draft: Boolean = false,
        prerelease: Boolean = false,
    ) = JSONObject()
        .put("tag_name", tag)
        .put("draft", draft)
        .put("prerelease", prerelease)
        .put("assets", JSONArray(assets))
        .toString()

    @Test
    fun aNewerReleaseWithItsApkAndChecksumsIsOffered() {
        val found = requireNotNull(newerRelease(release(), installed))
        assertEquals("0.1.0.101", found.version.toString())
        assertEquals("ngteams-0.1.0.101-android.apk", found.name)
        assertEquals("${RELEASE_DOWNLOADS}v0.1.0.101/ngteams-0.1.0.101-android.apk", found.url)
        assertEquals("${RELEASE_DOWNLOADS}v0.1.0.101/SHA256SUMS", found.checksumsUrl)
        assertEquals(1000L, found.size)
    }

    @Test
    fun theSameOrAnOlderReleaseIsNotOffered() {
        for (version in listOf("0.1.0.100", "0.1.0.99")) {
            val tag = "v$version"
            val assets = listOf(asset("ngteams-$version-android.apk", tag), asset("SHA256SUMS", tag))
            assertNull(newerRelease(release(tag = tag, assets = assets), installed))
        }
    }

    @Test
    fun aReleaseWithoutTheSignedApkIsNotOffered() {
        // a release published while no APK key existed has only the desktop assets
        assertNull(newerRelease(release(assets = listOf(asset("SHA256SUMS"))), installed))
        assertNull(newerRelease(release(assets = listOf(asset("ngteams-0.1.0.101-android.apk"))), installed))
        val unsigned = listOf(asset("ngteams-0.1.0.101-android-unsigned.apk"), asset("SHA256SUMS"))
        assertNull(newerRelease(release(assets = unsigned), installed))
    }

    @Test
    fun anAssetOutsideTheReleaseOrOutOfBoundsIsRefused() {
        val elsewhere = asset("ngteams-0.1.0.101-android.apk").put("browser_download_url", "https://example.com/x.apk")
        assertNull(newerRelease(release(assets = listOf(elsewhere, asset("SHA256SUMS"))), installed))
        val otherTag = asset("ngteams-0.1.0.101-android.apk", tag = "v0.1.0.102")
        assertNull(newerRelease(release(assets = listOf(otherTag, asset("SHA256SUMS"))), installed))
        val empty = asset("ngteams-0.1.0.101-android.apk", size = 0)
        assertNull(newerRelease(release(assets = listOf(empty, asset("SHA256SUMS"))), installed))
        val huge = asset("ngteams-0.1.0.101-android.apk", size = APK_LIMIT + 1)
        assertNull(newerRelease(release(assets = listOf(huge, asset("SHA256SUMS"))), installed))
        val apk = asset("ngteams-0.1.0.101-android.apk")
        val twice = listOf(apk, asset("ngteams-0.1.0.101-android.apk"), asset("SHA256SUMS"))
        assertNull(newerRelease(release(assets = twice), installed))
    }

    @Test
    fun draftsPrereleasesAndOtherTagsAreNotReleases() {
        assertNull(newerRelease(release(draft = true), installed))
        assertNull(newerRelease(release(prerelease = true), installed))
        assertNull(newerRelease(release(tag = "web-engine-abc"), installed))
        assertNull(newerRelease(release(tag = "0.1.0.101"), installed))
    }

    @Test(expected = JSONException::class)
    fun aBodyThatIsNotAReleaseThrows() {
        newerRelease("[]", installed)
    }
}
