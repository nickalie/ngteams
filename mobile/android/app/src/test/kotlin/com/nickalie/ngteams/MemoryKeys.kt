package com.nickalie.ngteams

import com.nickalie.ngteams.core.ffi.Platform
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey

/** A key in memory in place of the Android Keystore, which the JVM tests do not have. [lost] forgets it. */
class MemoryKeys : SealKeys {
    private var key: SecretKey? = null

    override fun existing(): SecretKey? = key

    override fun create(): SecretKey =
        KeyGenerator
            .getInstance("AES")
            .apply { init(256) }
            .generateKey()
            .also { key = it }

    fun lost() {
        key = null
    }
}

/** The sealer of the app over a key in memory. */
fun testPlatform(): Platform = SealingPlatform(MemoryKeys())
