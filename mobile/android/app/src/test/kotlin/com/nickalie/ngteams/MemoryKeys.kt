package com.nickalie.ngteams

import com.nickalie.ngteams.core.ffi.Platform
import java.security.GeneralSecurityException
import java.security.UnrecoverableKeyException
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.SecretKeySpec

/**
 * A key in memory in place of the Android Keystore, which the JVM tests do not have. [lost] forgets it, [broken] makes
 * it invalid, [failing] makes the next reads of the key fail.
 */
class MemoryKeys : SealKeys {
    private var key: SecretKey? = null
    private var failures = 0
    private var failure = KeyFailure.Unknown

    override fun existing(): SecretKey? {
        if (failures > 0) {
            failures -= 1
            throw UnrecoverableKeyException("made-up failure of the key")
        }
        return key
    }

    override fun create(): SecretKey =
        KeyGenerator
            .getInstance("AES")
            .apply { init(256) }
            .generateKey()
            .also { key = it }

    override fun failure(error: GeneralSecurityException): KeyFailure = failure

    fun lost() {
        key = null
    }

    /** A key that the cipher refuses, as a Keystore key that the device made invalid. */
    fun broken() {
        key = SecretKeySpec(ByteArray(5), "AES")
    }

    /** The next [times] reads of the key fail, each one as [failure] says. */
    fun failing(
        times: Int,
        failure: KeyFailure,
    ) {
        failures = times
        this.failure = failure
    }
}

/** The sealer of the app over a key in memory. */
fun testPlatform(): Platform = SealingPlatform(MemoryKeys(), pause = {})
