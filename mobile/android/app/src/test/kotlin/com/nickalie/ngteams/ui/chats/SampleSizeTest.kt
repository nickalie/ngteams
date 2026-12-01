package com.nickalie.ngteams.ui.chats

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The size that a message's picture is decoded at: never wider than needed, never more than [MOST_PIXELS]. */
class SampleSizeTest {
    private val widest = 770

    private fun assertBounded(
        width: Int,
        height: Int,
        sample: Int,
    ) {
        assertTrue(width.toLong() / sample * (height / sample) <= MOST_PIXELS)
    }

    @Test
    fun aLargePhotoIsDecodedNearTheDrawnWidth() {
        val sample = sampleSize(4032, 3024, widest)
        assertEquals(4, sample)
        assertTrue(4032 / sample >= widest)
        assertBounded(4032, 3024, sample)
    }

    @Test
    fun aTallScreenshotIsHeldUnderThePixelCap() {
        val sample = sampleSize(1080, 20_000, widest)
        assertEquals(4, sample)
        assertBounded(1080, 20_000, sample)
    }

    @Test
    fun aSmallPictureIsDecodedAtItsSize() {
        assertEquals(1, sampleSize(200, 100, widest))
        assertEquals(1, sampleSize(widest, widest, widest))
        assertEquals(2, sampleSize(widest * 2, widest, widest))
    }
}
