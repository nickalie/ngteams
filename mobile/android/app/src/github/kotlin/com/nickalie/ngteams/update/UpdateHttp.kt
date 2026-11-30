package com.nickalie.ngteams.update

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL

/** The network reads of the update. Call them off the main thread. A rate limit of GitHub throws [RateLimited]. */
interface UpdateHttp {
    /** The body of [url], at most [limit] bytes. */
    fun fetch(
        url: String,
        limit: Long,
    ): ByteArray

    /** Writes [url] into [into], which must be exactly [size] bytes. */
    fun download(
        url: String,
        into: File,
        size: Long,
    )
}

/**
 * [UpdateHttp] over [HttpURLConnection]. Only `https` URLs open. Like the desktop updater, each request sends the user
 * agent, and only the [LATEST_RELEASE_API] request sends the GitHub API headers.
 */
class UrlConnectionHttp(
    private val userAgent: String,
) : UpdateHttp {
    override fun fetch(
        url: String,
        limit: Long,
    ): ByteArray =
        open(url).use { body ->
            val bytes = ByteArrayOutputStream()
            copy(body, limit) { buffer, read -> bytes.write(buffer, 0, read) }
            bytes.toByteArray()
        }

    override fun download(
        url: String,
        into: File,
        size: Long,
    ) {
        val total =
            open(url).use { body ->
                into.outputStream().use { out -> copy(body, size) { buffer, read -> out.write(buffer, 0, read) } }
            }
        if (total != size) throw IOException("the download ended early")
    }

    private fun copy(
        body: InputStream,
        limit: Long,
        write: (ByteArray, Int) -> Unit,
    ): Long {
        val buffer = ByteArray(CHUNK)
        var total = 0L
        while (true) {
            val read = body.read(buffer)
            if (read < 0) return total
            total += read
            if (total > limit) throw IOException("the download is larger than the release says")
            write(buffer, read)
        }
    }

    private fun open(url: String): InputStream {
        if (!url.startsWith("https://")) throw IOException("not an https URL")
        val connection = URL(url).openConnection() as HttpURLConnection
        connection.connectTimeout = TIMEOUT_MS
        connection.readTimeout = TIMEOUT_MS
        connection.setRequestProperty("User-Agent", userAgent)
        if (url == LATEST_RELEASE_API) {
            connection.setRequestProperty("Accept", "application/vnd.github+json")
            connection.setRequestProperty("X-GitHub-Api-Version", "2022-11-28")
        }
        val status = connection.responseCode
        if (status != HttpURLConnection.HTTP_OK) {
            val limited =
                rateLimit(status, connection::getHeaderField, { reason(connection) }, System.currentTimeMillis())
            connection.disconnect()
            throw limited ?: IOException("GitHub answered $status")
        }
        return connection.inputStream
    }

    /** The start of the body of a refusal, which can name the secondary rate limit. */
    private fun reason(connection: HttpURLConnection): String =
        runCatching {
            connection.errorStream?.use { body ->
                val buffer = ByteArray(REASON_LIMIT)
                var length = 0
                while (length < buffer.size) {
                    val read = body.read(buffer, length, buffer.size - length)
                    if (read < 0) break
                    length += read
                }
                String(buffer, 0, length, Charsets.UTF_8)
            }
        }.getOrNull().orEmpty()

    private companion object {
        const val REASON_LIMIT = 4 * 1024
        const val CHUNK = 64 * 1024
        const val TIMEOUT_MS = 30_000
    }
}
