package com.nickalie.ngteams.ui.chats

import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.Picture
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** How many bytes of decoded pictures the app keeps. */
private const val KEPT_BYTES = 32 * 1024 * 1024

/** What a picture's load gave. */
sealed interface Loaded {
    data class Shown(
        val bitmap: ImageBitmap,
    ) : Loaded

    /** The service has no such picture, or it is not one that the app can show. */
    data object Missing : Loaded

    /** The read failed on the way: a later look reads it again. */
    data object Failed : Loaded
}

/**
 * The pictures of messages: read through the engine's download path ([ChatSource.picture], which keeps them for the
 * run and on disk), decoded off the main thread, and kept decoded while they fit [KEPT_BYTES].
 */
class Pictures(
    private val source: ChatSource,
) {
    private val kept =
        object : LruCache<String, ImageBitmap>(KEPT_BYTES) {
            override fun sizeOf(
                key: String,
                value: ImageBitmap,
            ) = value.width * value.height * 4
        }
    private val missing = mutableSetOf<String>()

    /** The picture [src] if it is decoded already. */
    fun kept(src: String): ImageBitmap? = kept.get(src)

    suspend fun load(src: String): Loaded {
        val known = kept.get(src)?.let(Loaded::Shown) ?: Loaded.Missing.takeIf { src in missing }
        return known ?: read(src)
    }

    /** Reads [src]: a read that fails on the way is not kept, so a later look reads it again. */
    private suspend fun read(src: String): Loaded =
        try {
            decode(src, source.picture(src))
        } catch (_: MobileException) {
            Loaded.Failed
        }

    private suspend fun decode(
        src: String,
        picture: Picture?,
    ): Loaded {
        val bitmap =
            picture?.let {
                withContext(Dispatchers.Default) {
                    BitmapFactory.decodeByteArray(it.bytes, 0, it.bytes.size)?.asImageBitmap()
                }
            }
        if (bitmap == null) {
            missing += src
            return Loaded.Missing
        }
        kept.put(src, bitmap)
        return Loaded.Shown(bitmap)
    }
}
