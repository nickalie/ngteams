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
    private val replaced = mutableListOf<String>()
    private var pauses = 0
    private val platform = SealingPlatform(keys, replaced = { replaced += it }, pause = { pauses += 1 })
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
        assertEquals(listOf("InvalidKeyException"), replaced)
    }

    @Test
    fun aKeyThatFailsOnceSealsAgainWithTheSameKey() {
        val sealed = platform.seal(secret)
        keys.failing(1, KeyFailure.Unknown)
        assertArrayEquals(secret, platform.open(platform.seal(secret)))
        assertArrayEquals(secret, platform.open(sealed))
        assertEquals(emptyList<String>(), replaced)
        assertEquals(1, pauses)
    }

    @Test
    fun aShortFailureOfTheKeystoreFailsTheSealAndKeepsTheKey() {
        val sealed = platform.seal(secret)
        keys.failing(1, KeyFailure.Transient)
        val failed = assertThrows(PlatformException.Key::class.java) { platform.seal(secret) }
        assertEquals("UnrecoverableKeyException", failed.reason)
        assertEquals(0, pauses)
        assertArrayEquals(secret, platform.open(sealed))
        assertEquals(emptyList<String>(), replaced)
    }

    @Test
    fun aKeyThatFailsTwiceOrIsDeadIsReplaced() {
        val sealed = platform.seal(secret)
        keys.failing(2, KeyFailure.Unknown)
        assertArrayEquals(secret, platform.open(platform.seal(secret)))
        assertThrows(PlatformException.Key::class.java) { platform.open(sealed) }

        val second = platform.seal(secret)
        keys.failing(1, KeyFailure.Dead)
        assertArrayEquals(secret, platform.open(platform.seal(secret)))
        assertThrows(PlatformException.Key::class.java) { platform.open(second) }
        assertEquals(listOf("UnrecoverableKeyException", "UnrecoverableKeyException"), replaced)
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
