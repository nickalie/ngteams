package com.nickalie.ngteams.ui

import android.app.Application
import android.net.Uri
import androidx.test.core.app.ApplicationProvider
import com.nickalie.ngteams.R
import com.nickalie.ngteams.ui.signin.CaFileException
import com.nickalie.ngteams.ui.signin.CaFiles
import com.nickalie.ngteams.ui.signin.Said
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

/** The copy of a picked certificate authority file next to the accounts file. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class CaFilesTest {
    @get:Rule
    val dir = TemporaryFolder()

    private val pem = "-----BEGIN CERTIFICATE-----\nmade-up\n-----END CERTIFICATE-----\n".toByteArray()

    private fun caFiles(kept: File) =
        CaFiles(kept, ApplicationProvider.getApplicationContext<Application>().contentResolver)

    @Test
    fun aPickedFileIsCopiedOneTimeUnderANameOfItsBytes() =
        runTest {
            val kept = File(dir.root, "config/certificates")
            val picked = dir.newFile("ca.pem").apply { writeBytes(pem) }
            val same = dir.newFile("again.pem").apply { writeBytes(pem) }

            val first = caFiles(kept).keep(Uri.fromFile(picked))
            val second = caFiles(kept).keep(Uri.fromFile(same))

            assertEquals("ca.pem", first.name)
            assertEquals("again.pem", second.name)
            assertEquals(first.path, second.path)
            assertArrayEquals(pem, File(first.path).readBytes())
            assertEquals(listOf(File(first.path).name), kept.list()?.toList())
        }

    @Test
    fun aFileThatIsMissingOrTooLargeIsNotKept() {
        val kept = File(dir.root, "kept")
        val missing = Uri.fromFile(File(dir.root, "missing.pem"))
        val large = Uri.fromFile(dir.newFile("large.pem").apply { writeBytes(ByteArray((1 shl 20) + 1)) })

        val unread = assertThrows(CaFileException::class.java) { runBlocking { caFiles(kept).keep(missing) } }
        assertEquals(Said(res = R.string.sign_in_ca_unread), unread.said)
        val tooLarge = assertThrows(CaFileException::class.java) { runBlocking { caFiles(kept).keep(large) } }
        assertEquals(Said(res = R.string.sign_in_ca_too_large), tooLarge.said)
        assertEquals(emptyList<String>(), kept.list().orEmpty().toList())
    }
}
