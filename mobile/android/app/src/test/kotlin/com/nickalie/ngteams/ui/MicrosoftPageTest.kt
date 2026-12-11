package com.nickalie.ngteams.ui

import android.content.Intent
import android.net.Uri
import android.webkit.WebResourceRequest
import android.webkit.WebView
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.core.ffi.MicrosoftSignInEnd
import com.nickalie.ngteams.core.ffi.MicrosoftSignInInterface
import com.nickalie.ngteams.core.ffi.PageVerdict
import com.nickalie.ngteams.core.ffi.SignInPage
import com.nickalie.ngteams.ui.signin.EXTRA_PAGE
import com.nickalie.ngteams.ui.signin.OpenPage
import com.nickalie.ngteams.ui.signin.PageGuardClient
import com.nickalie.ngteams.ui.signin.PageStatus
import com.nickalie.ngteams.ui.signin.SignInActivity
import com.nickalie.ngteams.ui.signin.SignInPages
import com.nickalie.ngteams.ui.signin.UNTRUSTED_CERTIFICATE
import com.nickalie.ngteams.ui.signin.WEB_PROCESS_ENDED
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

private const val AUTHORIZE = "https://login.microsoftonline.com/organizations/oauth2/v2.0/authorize?state=made-up"

/** A sign-in of a test: [verdicts] by URL (else [PageVerdict.DENY]); each call recorded. */
private class FakeSignIn(
    private val verdicts: Map<String, PageVerdict> = emptyMap(),
) : MicrosoftSignInInterface {
    val calls = mutableListOf<String>()

    override suspend fun page(): SignInPage? = null

    override fun decide(
        method: String,
        url: String,
        navigation: Boolean,
    ): PageVerdict {
        calls += "decide $method $url $navigation"
        return verdicts[url] ?: PageVerdict.DENY
    }

    override fun trustsCertificate(der: ByteArray): Boolean = false

    override fun closePage() {
        calls += "close"
    }

    override fun fail(reason: String) {
        calls += "fail $reason"
    }

    override suspend fun finish(): MicrosoftSignInEnd =
        MicrosoftSignInEnd.Signed(AccountInfo("x", "x", null, null, true, false))
}

private fun request(
    url: String,
    method: String = "GET",
    mainFrame: Boolean = true,
): WebResourceRequest =
    object : WebResourceRequest {
        override fun getUrl(): Uri = Uri.parse(url)

        override fun isForMainFrame() = mainFrame

        override fun isRedirect() = false

        override fun hasGesture() = false

        override fun getMethod() = method

        override fun getRequestHeaders(): Map<String, String> = emptyMap()
    }

/** The guard of the page in the WebView and the window's refusal when the WebView cannot keep the page in the gate. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class MicrosoftPageTest {
    private val view get() = WebView(ApplicationProvider.getApplicationContext())

    @Test
    fun theFacadeDecidesEachRequestAndARedirectEndsThePage() {
        val redirect = "https://login.microsoftonline.com/common/oauth2/nativeclient?code=made-up"
        val signIn = FakeSignIn(mapOf(AUTHORIZE to PageVerdict.ALLOW, redirect to PageVerdict.REDIRECT))
        var ends = 0
        val statuses = mutableListOf<PageStatus>()
        val client = PageGuardClient(signIn, onEnd = { ends += 1 }, onStatus = { statuses += it })

        assertNull(client.shouldInterceptRequest(view, request(AUTHORIZE)))
        assertEquals(false, client.shouldOverrideUrlLoading(view, request(AUTHORIZE)))
        val refused = client.shouldInterceptRequest(view, request("https://elsewhere.example.test/x", "POST", false))
        assertNotNull(refused)
        assertEquals(403, refused?.statusCode)
        assertEquals(true, client.shouldOverrideUrlLoading(view, request("https://idp.example.test/")))
        assertEquals(0, ends)
        assertEquals(true, client.shouldOverrideUrlLoading(view, request(redirect)))
        assertEquals(1, ends)
        assertEquals(
            listOf(
                "decide GET $AUTHORIZE true",
                "decide GET $AUTHORIZE true",
                "decide POST https://elsewhere.example.test/x false",
                "decide GET https://idp.example.test/ true",
                "decide GET $redirect true",
            ),
            signIn.calls,
        )

        client.onPageStarted(view, AUTHORIZE, null)
        client.onPageCommitVisible(view, AUTHORIZE)
        val failure = "net::ERR_TUNNEL_CONNECTION_FAILED"
        client.notLoaded(mainFrame = false, "https://made-up.example.test/pixel.gif", failure)
        client.notLoaded(mainFrame = true, AUTHORIZE, failure)
        // the error page of the failed load starts and shows: the failure stays
        client.onPageStarted(view, AUTHORIZE, null)
        client.onPageCommitVisible(view, AUTHORIZE)
        client.onPageStarted(view, redirect, null)
        assertEquals(
            listOf(PageStatus.Loading, PageStatus.Shown, PageStatus.Failed(failure), PageStatus.Loading),
            statuses,
        )
    }

    @Test
    fun aRefusedCertificateOfTheMainFrameSaysThePageDidNotLoad() {
        val statuses = mutableListOf<PageStatus>()
        val client = PageGuardClient(FakeSignIn(), onEnd = {}, onStatus = { statuses += it })
        client.shouldInterceptRequest(view, request(AUTHORIZE))
        client.refused("https://made-up.example.test/pixel.gif")
        client.refused(null)
        assertEquals(emptyList<PageStatus>(), statuses)
        client.refused(AUTHORIZE)
        assertEquals(listOf(PageStatus.Failed(UNTRUSTED_CERTIFICATE)), statuses)
    }

    @Test
    fun aGoneWebProcessFailsTheSignIn() {
        val signIn = FakeSignIn()
        var ends = 0
        val client = PageGuardClient(signIn, onEnd = { ends += 1 }, onStatus = {})
        assertEquals(true, client.onRenderProcessGone(view, null))
        assertEquals(listOf("fail $WEB_PROCESS_ENDED"), signIn.calls)
        assertEquals(1, ends)
    }

    @Test
    fun withoutTheProxyOfTheWebViewTheWindowFailsTheSignInAndCloses() {
        val signIn = FakeSignIn()
        val id = SignInPages.put(OpenPage(signIn, SignInPage(AUTHORIZE, "http://127.0.0.1:1", "")))
        val intent =
            Intent(ApplicationProvider.getApplicationContext(), SignInActivity::class.java).putExtra(EXTRA_PAGE, id)
        ActivityScenario.launch<SignInActivity>(intent).use { }
        val refusal = "fail this phone's WebView can't route the sign-in page through its host gate"
        assertEquals(refusal, signIn.calls.first())
        assertEquals("close", signIn.calls.last())
        assertNull(SignInPages.get(id))
    }

    @Test
    fun aWindowWithoutItsPageClosesAtOnce() {
        val intent = Intent(ApplicationProvider.getApplicationContext(), SignInActivity::class.java)
        ActivityScenario.launch<SignInActivity>(intent).use { scenario ->
            assertEquals(Lifecycle.State.DESTROYED, scenario.state)
        }
    }
}
