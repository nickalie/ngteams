package com.nickalie.ngteams.ui.signin

import android.content.ContentResolver
import android.net.Uri
import android.provider.OpenableColumns
import com.nickalie.ngteams.R
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest

/** A PEM file of some certificates is a few KB. This limit only stops a wrong pick. */
private const val MAX_BYTES = 1 shl 20
private const val NAME_HEX = 16

/** Why a picked file was not kept. */
class CaFileException(
    val said: Said,
    cause: Throwable? = null,
) : Exception(cause)

/**
 * The certificate authority files of the own servers, as the user picks them with the file picker of the system. The
 * app keeps a copy in [dir], next to the accounts file, because a picked document can become unreadable later. The
 * name of a copy comes from its bytes, so the same file is kept one time.
 */
class CaFiles(
    private val dir: File,
    private val resolver: ContentResolver,
) {
    /** Copies the document [uri]. */
    suspend fun keep(uri: Uri): CaChoice =
        withContext(Dispatchers.IO) {
            val bytes =
                try {
                    resolver.openInputStream(uri)?.use(::readLimited)
                } catch (_: IOException) {
                    null
                } catch (_: SecurityException) {
                    null
                } ?: throw CaFileException(Said(res = R.string.sign_in_ca_unread))
            if (bytes.size > MAX_BYTES) throw CaFileException(Said(res = R.string.sign_in_ca_too_large))
            val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
            val name = digest.joinToString("") { "%02x".format(it) }.take(NAME_HEX)
            val copy = File(dir, "ca-$name.pem")
            try {
                dir.mkdirs()
                val partial = File(dir, "${copy.name}.partial")
                partial.writeBytes(bytes)
                if (!partial.renameTo(copy)) throw IOException("rename")
            } catch (error: IOException) {
                throw CaFileException(Said(res = R.string.sign_in_ca_unread), error)
            }
            CaChoice(name = displayName(uri) ?: copy.name, path = copy.absolutePath)
        }

    /** The bytes of [input], at most one buffer more than [MAX_BYTES]. */
    private fun readLimited(input: InputStream): ByteArray {
        val out = ByteArrayOutputStream()
        val buffer = ByteArray(DEFAULT_BUFFER_SIZE)
        while (out.size() <= MAX_BYTES) {
            val read = input.read(buffer)
            if (read < 0) break
            out.write(buffer, 0, read)
        }
        return out.toByteArray()
    }

    private fun displayName(uri: Uri): String? =
        try {
            resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) cursor.getString(0) else null
            }
        } catch (_: IllegalArgumentException) {
            null
        } ?: uri.lastPathSegment
}
