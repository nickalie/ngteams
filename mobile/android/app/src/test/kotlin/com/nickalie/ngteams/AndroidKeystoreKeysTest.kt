package com.nickalie.ngteams

import android.app.Application
import android.security.KeyStoreException
import android.security.keystore.KeyPermanentlyInvalidatedException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.security.InvalidKeyException
import java.security.UnrecoverableKeyException

/** How the Keystore key sorts a failure: the seal replaces the key at once only for a dead one. */
@RunWith(RobolectricTestRunner::class)
// The plain Application loads no native library, so the SDK 32 sandbox can start too.
@Config(sdk = [36], application = Application::class)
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

    @Test
    fun aTransientKeystoreFailureInTheCausesIsTransient() {
        val busy = busyKeystore()
        assertTrue(busy.isTransientFailure)
        assertEquals(KeyFailure.Transient, keys.failure(InvalidKeyException("outer", busy)))
    }

    @Test
    @Config(sdk = [32])
    fun aTransientKeystoreFailureBeforeAndroid13IsUnknown() {
        assertEquals(KeyFailure.Unknown, keys.failure(InvalidKeyException("outer", busyKeystore())))
    }

    // The (code, message) constructor is hidden; the framework makes these exceptions itself.
    private fun busyKeystore(): KeyStoreException =
        KeyStoreException::class.java
            .getConstructor(Int::class.javaPrimitiveType, String::class.java)
            .newInstance(SECURE_HW_BUSY, "made-up")

    private companion object {
        // KeyMint ErrorCode.SECURE_HW_BUSY, which the framework marks as a retryable failure.
        const val SECURE_HW_BUSY = -48
    }
}
