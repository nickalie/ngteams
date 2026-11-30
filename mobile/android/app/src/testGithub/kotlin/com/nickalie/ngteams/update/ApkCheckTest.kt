package com.nickalie.ngteams.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

/** The certificate check of a downloaded APK, with synthetic certificate bytes and a fake APK reader. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class ApkCheckTest {
    @get:Rule
    val folder = TemporaryFolder()

    // SHA-256 of the bytes "abc" (FIPS 180-2 test vector), as the certificate of the synthetic signer
    private val signer = "abc".toByteArray()
    private val committed = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    private val other = "def".toByteArray()

    @Test
    fun onlyOneSignerWithTheCommittedCertificatePasses() {
        assertTrue(ApkCheck.signedBy(listOf(signer), committed))
        assertFalse(ApkCheck.signedBy(listOf(other), committed))
        assertFalse(ApkCheck.signedBy(emptyList(), committed))
        assertFalse(ApkCheck.signedBy(listOf(signer, other), committed))
        assertFalse(ApkCheck.signedBy(listOf(signer, signer), committed))
        // the placeholder gives an empty certificate, and the check never passes with it
        assertFalse(ApkCheck.signedBy(listOf(signer), ""))
        assertFalse(ApkCheck.signedBy(listOf(signer), committed.uppercase()))
    }

    @Test
    fun theChecksumListGivesTheLineOfTheApk() {
        val apkSum = "a".repeat(64)
        val sums = "${"b".repeat(64)}  ngteams-0.1.0.1.tar.gz\n$apkSum *ngteams-0.1.0.1-android.apk\n"
        assertEquals(apkSum, ApkCheck.checksumOf(sums, "ngteams-0.1.0.1-android.apk"))
        assertNull(ApkCheck.checksumOf(sums, "ngteams-0.1.0.2-android.apk"))
        assertNull(ApkCheck.checksumOf("nothex  ngteams-0.1.0.1-android.apk", "ngteams-0.1.0.1-android.apk"))
        assertNull(ApkCheck.checksumOf("$sums$apkSum  ngteams-0.1.0.1-android.apk\n", "ngteams-0.1.0.1-android.apk"))
    }

    private val name = "ngteams-0.1.0.2-android.apk"

    private fun download(): Pair<File, String> {
        val apk = File(folder.newFolder(), name).apply { writeText("synthetic apk") }
        return apk to "${apk.inputStream().use(ApkCheck::sha256)}  $name\n"
    }

    private fun check(facts: ApkFacts?) =
        ApkCheck({ facts }, InstalledApp("com.nickalie.ngteams", versionCode = 1), committed)

    private fun refusal(
        facts: ApkFacts?,
        sums: String? = null,
    ): String? {
        val (apk, listed) = download()
        return assertThrows(ApkRefused::class.java) { check(facts).verify(apk, name, sums ?: listed) }.message
    }

    @Test
    fun theApkOfThisAppWithTheCommittedKeyPasses() {
        val (apk, sums) = download()
        check(ApkFacts("com.nickalie.ngteams", 2, listOf(signer))).verify(apk, name, sums)
    }

    @Test
    fun anApkWithAnotherKeyIsRefused() {
        val refused = "the APK is not signed with the ngteams key"
        assertEquals(refused, refusal(ApkFacts("com.nickalie.ngteams", 2, listOf(other))))
        assertEquals(refused, refusal(ApkFacts("com.nickalie.ngteams", 2, emptyList())))
    }

    @Test
    fun anotherAppAnOlderVersionOrAnUnreadableFileIsRefused() {
        assertEquals("the APK is not ngteams", refusal(ApkFacts("com.example.other", 2, listOf(signer))))
        assertEquals("the APK is not newer than this app", refusal(ApkFacts("com.nickalie.ngteams", 1, listOf(signer))))
        assertEquals("the download is not an APK", refusal(null))
    }

    @Test
    fun aDownloadThatDoesNotMatchTheChecksumsIsRefused() {
        val facts = ApkFacts("com.nickalie.ngteams", 2, listOf(signer))
        assertEquals("the download does not match SHA256SUMS", refusal(facts, "${"0".repeat(64)}  $name\n"))
        assertEquals("SHA256SUMS of the release does not list $name", refusal(facts, ""))
    }
}
