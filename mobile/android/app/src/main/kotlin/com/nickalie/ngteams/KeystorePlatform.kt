package com.nickalie.ngteams

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.security.KeyStoreException
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.util.Log
import com.nickalie.ngteams.core.ffi.Platform
import com.nickalie.ngteams.core.ffi.PlatformException
import java.security.GeneralSecurityException
import java.security.InvalidKeyException
import java.security.KeyStore
import java.security.ProviderException
import java.security.UnrecoverableKeyException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** How long a seal waits before it tries the same key again: a short failure of the Keystore can end in this time. */
private const val RETRY_PAUSE_MS = 250L

/** The first byte of a sealed secret: the form of the bytes after it (the IV, then the cipher text with its tag). */
private const val FORM: Byte = 1
private const val IV_BYTES = 12
private const val TAG_BITS = 128
private const val TRANSFORMATION = "AES/GCM/NoPadding"

/** Where the sealer gets its key. */
interface SealKeys {
    /** The key, or null when there is none (it was never made, or the Keystore lost it). */
    fun existing(): SecretKey?

    /** A new key in place of the old one. */
    fun create(): SecretKey

    /** What a failure of the key ([existing] or the cipher with its key) says about the key. */
    fun failure(error: GeneralSecurityException): KeyFailure
}

/** What a failure of a key says about it. */
enum class KeyFailure {
    /** The key is invalid for good: only a new key seals again. */
    Dead,

    /** The Keystore says that the failure is for a short time (Android 13 and later only): the key stays. */
    Transient,

    /** Nothing more is known. */
    Unknown,
}

/**
 * The platform of the facade: it seals each secret of the facade (the tokens of the accounts) with AES-256-GCM under
 * one key of [keys]. A seal makes the key if there is none, or a new one if the key is invalid: dead, or failed twice
 * (with [pause] between the two tries) and not for a short time. Each replacement goes to [replaced] by the name of its
 * failure. An open fails if the key is
 * gone or invalid, so the facade shows the account signed out, and its next sign-in seals with a new key.
 */
class SealingPlatform(
    private val keys: SealKeys,
    private val replaced: (String) -> Unit = {},
    private val pause: () -> Unit = { Thread.sleep(RETRY_PAUSE_MS) },
) : Platform {
    private val lock = Any()

    override fun seal(plain: ByteArray): ByteArray =
        guarded {
            // under the lock, so that no seal uses a key that a replacement then makes useless
            synchronized(lock) {
                try {
                    sealWith(keys.existing() ?: keys.create(), plain)
                } catch (error: GeneralSecurityException) {
                    sealAfter(error, plain)
                }
            }
        }

    /** The seal after [error]: with the same key again, or with a new key if [error] shows that the key is invalid. */
    private fun sealAfter(
        error: GeneralSecurityException,
        plain: ByteArray,
    ): ByteArray {
        val failure = failureOf(error)
        if (failure == null || failure == KeyFailure.Transient) throw error
        val again = if (failure == KeyFailure.Unknown) sealAgain(plain) else null
        return again ?: replace(error, plain)
    }

    /** The seal with the same key again, or null when the key failed again, and not for a short time. */
    @Suppress("SwallowedException")
    private fun sealAgain(plain: ByteArray): ByteArray? =
        try {
            pause()
            sealWith(keys.existing() ?: keys.create(), plain)
        } catch (again: GeneralSecurityException) {
            val failure = failureOf(again)
            if (failure == null || failure == KeyFailure.Transient) throw again
            null
        }

    private fun replace(
        error: GeneralSecurityException,
        plain: ByteArray,
    ): ByteArray {
        replaced(error.javaClass.simpleName)
        return sealWith(keys.create(), plain)
    }

    /** What [error] says about the key, or null when it is no failure of the key. */
    private fun failureOf(error: GeneralSecurityException): KeyFailure? =
        if (error is InvalidKeyException || error is UnrecoverableKeyException) keys.failure(error) else null

    private fun sealWith(
        key: SecretKey,
        plain: ByteArray,
    ): ByteArray {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key)
        val iv = cipher.iv
        check(iv.size == IV_BYTES) { "the IV has ${iv.size} bytes" }
        return byteArrayOf(FORM) + iv + cipher.doFinal(plain)
    }

    override fun open(sealed: ByteArray): ByteArray =
        guarded {
            if (sealed.size <= 1 + IV_BYTES || sealed[0] != FORM) {
                throw PlatformException.Key("the sealed bytes have an unknown form")
            }
            val key = synchronized(lock) { keys.existing() } ?: throw PlatformException.Key("the key is gone")
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, sealed, 1, IV_BYTES))
            cipher.doFinal(sealed, 1 + IV_BYTES, sealed.size - 1 - IV_BYTES)
        }

    /**
     * [work], with a failure of the key or the cipher as [PlatformException.Key]: its name only, never the bytes. The
     * generated exception takes no cause, so only that name crosses into Rust.
     */
    @Suppress("SwallowedException")
    private fun guarded(work: () -> ByteArray): ByteArray =
        try {
            work()
        } catch (error: GeneralSecurityException) {
            throw PlatformException.Key(error.javaClass.simpleName)
        } catch (error: ProviderException) {
            throw PlatformException.Key(error.javaClass.simpleName)
        } catch (error: IllegalStateException) {
            throw PlatformException.Key(error.javaClass.simpleName)
        }
}

/**
 * The key in the Android Keystore: AES-256 for GCM, in StrongBox when the device has one. It needs no user
 * authentication, so the app can renew tokens while the screen is locked. The key never leaves the Keystore.
 */
class AndroidKeystoreKeys(
    private val strongBox: Boolean,
) : SealKeys {
    override fun existing(): SecretKey? {
        val store = KeyStore.getInstance(PROVIDER).apply { load(null) }
        return store.getKey(ALIAS, null) as? SecretKey
    }

    override fun create(): SecretKey =
        if (strongBox) {
            try {
                generate(strongBox = true)
            } catch (_: StrongBoxUnavailableException) {
                generate(strongBox = false)
            }
        } else {
            generate(strongBox = false)
        }

    override fun failure(error: GeneralSecurityException): KeyFailure {
        val chain = generateSequence<Throwable>(error) { it.cause }.take(CAUSES).toList()
        return when {
            chain.any { it is KeyPermanentlyInvalidatedException } -> KeyFailure.Dead

            Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                chain.any { it is KeyStoreException && it.isTransientFailure } -> KeyFailure.Transient

            else -> KeyFailure.Unknown
        }
    }

    private fun generate(strongBox: Boolean): SecretKey {
        val spec =
            KeyGenParameterSpec
                .Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(KEY_BITS)
                .setRandomizedEncryptionRequired(true)
                .setUserAuthenticationRequired(false)
                .setIsStrongBoxBacked(strongBox)
                .build()
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER)
        generator.init(spec)
        return generator.generateKey()
    }

    private companion object {
        const val PROVIDER = "AndroidKeyStore"
        const val ALIAS = "ngteams-secrets"
        const val KEY_BITS = 256
        const val CAUSES = 8
    }
}

/** The platform of the app: the sealer over the Keystore key of [context]'s device. */
fun keystorePlatform(context: Context): Platform =
    SealingPlatform(
        AndroidKeystoreKeys(
            strongBox = context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE),
        ),
        replaced = { failure -> Log.w("ngteams", "the Keystore key was replaced after $failure") },
    )
