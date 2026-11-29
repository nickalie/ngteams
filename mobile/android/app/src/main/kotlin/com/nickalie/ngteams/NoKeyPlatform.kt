package com.nickalie.ngteams

import com.nickalie.ngteams.core.ffi.Platform
import com.nickalie.ngteams.core.ffi.PlatformException

/** A platform without a Keystore key: no account can sign in, so the facade never stores a token. */
object NoKeyPlatform : Platform {
    override fun seal(plain: ByteArray): ByteArray = throw PlatformException.Key("no Keystore key")

    override fun open(sealed: ByteArray): ByteArray = throw PlatformException.Key("no Keystore key")
}
