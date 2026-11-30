package com.nickalie.ngteams

import android.security.keystore.KeyPermanentlyInvalidatedException
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.security.InvalidKeyException
import java.security.UnrecoverableKeyException

/** How the Keystore key sorts a failure: the seal replaces the key at once only for a dead one. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class AndroidKeystoreKeysTest {
    private val keys = AndroidKeystoreKeys(strongBox = false)

    @Test
    fun aPermanentlyInvalidKeyIsDead() {
        assertEquals(KeyFailure.Dead, keys.failure(KeyPermanentlyInvalidatedException()))
    }

    @Test
    fun aPermanentlyInvalidKeyInTheCausesIsDead() {
        val cause = KeyPermanentlyInvalidatedException("made-up")
        val chain = InvalidKeyException("outer", IllegalStateException("middle", cause))
        assertEquals(KeyFailure.Dead, keys.failure(chain))
    }

    @Test
    fun anyOtherFailureIsUnknown() {
        assertEquals(KeyFailure.Unknown, keys.failure(UnrecoverableKeyException("made-up")))
        assertEquals(KeyFailure.Unknown, keys.failure(InvalidKeyException("outer", IllegalStateException("inner"))))
    }
}
