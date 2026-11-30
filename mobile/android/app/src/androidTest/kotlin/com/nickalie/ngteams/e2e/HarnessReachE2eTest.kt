package com.nickalie.ngteams.e2e

import android.util.Base64
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.net.InetSocketAddress
import java.net.Socket
import java.net.URI
import java.net.URL
import java.security.KeyStore
import java.security.cert.CertPathValidatorException
import java.security.cert.CertificateFactory
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.TrustManagerFactory

private const val TIMEOUT_MILLIS = 10_000

/**
 * The services of the harness, from the device through `adb reverse`: the own server answers over TLS with the
 * certificate of the test certificate authority, the system trust fails its TLS handshake, so only the test
 * certificate authority trusts it, and the mock service answers HTTP on loopback. The instrumentation
 * arguments of scripts/android-e2e.sh give the origins and the PEM of the certificate authority (base64).
 */
@RunWith(AndroidJUnit4::class)
class HarnessReachE2eTest {
    private val arguments = InstrumentationRegistry.getArguments()

    private fun argument(name: String): String =
        checkNotNull(arguments.getString(name)) { "no instrumentation argument $name (run scripts/android-e2e.sh)" }

    @Test
    fun theOwnServerAnswersOverTlsWithTheTestCertificateAuthority() {
        val connection = URL("${argument("ownOrigin")}/health/live").openConnection() as HttpsURLConnection
        connection.sslSocketFactory = trusting(argument("caPem")).socketFactory
        connection.connectTimeout = TIMEOUT_MILLIS
        connection.readTimeout = TIMEOUT_MILLIS
        try {
            assertEquals(HttpsURLConnection.HTTP_NO_CONTENT, connection.responseCode)
        } finally {
            connection.disconnect()
        }
    }

    @Test
    fun theOwnServerFailsTheTlsHandshakeWithTheSystemTrust() {
        // only the test certificate authority trusts the certificate of the own server
        val connection = URL("${argument("ownOrigin")}/health/live").openConnection() as HttpsURLConnection
        connection.connectTimeout = TIMEOUT_MILLIS
        connection.readTimeout = TIMEOUT_MILLIS
        try {
            val error = assertThrows(SSLHandshakeException::class.java) { connection.responseCode }
            // a closed connection or a TLS alert also fails the handshake, but only a trust failure proves the check
            assertTrue(
                "the handshake failed for a different reason: $error",
                generateSequence<Throwable>(error) { it.cause }.any { it is CertPathValidatorException },
            )
        } finally {
            connection.disconnect()
        }
    }

    @Test
    fun theMockServiceAnswersOnLoopback() {
        // a plain socket: the network security config of the app permits no cleartext HTTP, and the app does not
        // need it (the Rust transport reaches the mock in a later part)
        val origin = URI(argument("mockOrigin"))
        Socket().use { socket ->
            socket.connect(InetSocketAddress(origin.host, origin.port), TIMEOUT_MILLIS)
            socket.soTimeout = TIMEOUT_MILLIS
            socket.getOutputStream().write(
                "GET / HTTP/1.1\r\nHost: ${origin.authority}\r\nConnection: close\r\n\r\n".toByteArray(),
            )
            val status =
                socket
                    .getInputStream()
                    .bufferedReader()
                    .readLine()
                    .orEmpty()
            assertTrue("the status line: $status", status.startsWith("HTTP/1.1 "))
        }
    }

    /** A TLS context that trusts only the certificate authority in [pemBase64]. */
    private fun trusting(pemBase64: String): SSLContext {
        val pem = Base64.decode(pemBase64, Base64.DEFAULT)
        val authority = CertificateFactory.getInstance("X.509").generateCertificate(pem.inputStream())
        val store = KeyStore.getInstance(KeyStore.getDefaultType())
        store.load(null, null)
        store.setCertificateEntry("e2e", authority)
        val trust = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
        trust.init(store)
        return SSLContext.getInstance("TLS").apply { init(null, trust.trustManagers, null) }
    }
}
