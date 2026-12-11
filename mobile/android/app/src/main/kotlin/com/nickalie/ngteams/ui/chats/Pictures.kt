package com.nickalie.ngteams.ui.chats

import android.content.res.Resources
import android.graphics.Bitmap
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

/** The most pixels of one decoded picture: far below what a canvas draws, and a few fit [KEPT_BYTES]. */
internal const val MOST_PIXELS = 4_000_000L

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
 * run and on disk), decoded off the main thread at about the size they are drawn at (a photo's original is far
 * bigger), and kept decoded while they fit [KEPT_BYTES]. [readPicture] reads one by its key: a message picture's
 * `src`, or a team's id ([ChatSource.teamPicture]).
 */
class Pictures(
    private val readPicture: suspend (String) -> Picture?,
) {
    constructor(source: ChatSource) : this(source::picture)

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
            decode(src, readPicture(src))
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
                    decodeSmall(it.bytes, widest())?.asImageBitmap()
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

/** The widest a message's picture is drawn, in pixels. */
private fun widest(): Int = (PictureMax.value * Resources.getSystem().displayMetrics.density).toInt().coerceAtLeast(1)

/**
 * The power of two that a [width] by [height] picture is decoded below its size: as large as keeps it at least
 * [widest] pixels wide, and larger while it has more than [MOST_PIXELS].
 */
internal fun sampleSize(
    width: Int,
    height: Int,
    widest: Int,
): Int {
    var sample = 1
    while (width / (sample * 2) >= widest || width.toLong() / sample * (height / sample) > MOST_PIXELS) {
        sample *= 2
    }
    return sample
}

/**
 * [bytes] decoded at a power of two below their size ([sampleSize]); `null` when they are not a picture or do not fit
 * in memory.
 */
internal fun decodeSmall(
    bytes: ByteArray,
    widest: Int,
): Bitmap? {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
    val options = BitmapFactory.Options().apply { inSampleSize = sampleSize(bounds.outWidth, bounds.outHeight, widest) }
    return try {
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
    } catch (_: OutOfMemoryError) {
        null
    }
}
