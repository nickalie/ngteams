package com.nickalie.ngteams

import com.nickalie.ngteams.core.ffi.PlatformException
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test

class SealingPlatformTest {
    private val keys = MemoryKeys()
    private val platform = SealingPlatform(keys)
    private val secret = "a made-up refresh token".toByteArray()

    @Test
    fun theFirstSealMakesTheKeyAndTheSealedBytesOpenAgain() {
        assertNull(keys.existing())
        val sealed = platform.seal(secret)
        assertNotNull(keys.existing())
        assertArrayEquals(secret, platform.open(sealed))
    }

    @Test
    fun theSealedBytesHoldNoPlainTextAndTwoSealsDiffer() {
        val one = platform.seal(secret)
        val two = platform.seal(secret)
        assertFalse(one.contentEquals(two))
        assertFalse(String(one, Charsets.ISO_8859_1).contains("refresh token"))
        assertEquals(1 + 12 + secret.size + 16, one.size)
    }

    @Test
    fun aLostKeyOpensNothingAndTheNextSealMakesANewKey() {
        val sealed = platform.seal(secret)
        keys.lost()
        val lost = assertThrows(PlatformException.Key::class.java) { platform.open(sealed) }
        assertEquals("the key is gone", lost.reason)

        val again = platform.seal(secret)
        assertArrayEquals(secret, platform.open(again))
        // the bytes of the old key do not open with the new one
        assertThrows(PlatformException.Key::class.java) { platform.open(sealed) }
    }

    @Test
    fun anInvalidKeyOpensNothingAndTheNextSealMakesANewKey() {
        val sealed = platform.seal(secret)
        keys.broken()
        assertThrows(PlatformException.Key::class.java) { platform.open(sealed) }

        val again = platform.seal(secret)
        assertArrayEquals(secret, platform.open(again))
    }

    @Test
    fun changedOrStrangeBytesDoNotOpen() {
        val sealed = platform.seal(secret)
        sealed[sealed.size - 1] = (sealed.last() + 1).toByte()
        assertThrows(PlatformException.Key::class.java) { platform.open(sealed) }
        assertThrows(PlatformException.Key::class.java) { platform.open(byteArrayOf(2) + ByteArray(40)) }
        assertThrows(PlatformException.Key::class.java) { platform.open(byteArrayOf(1, 2, 3)) }
    }
}
