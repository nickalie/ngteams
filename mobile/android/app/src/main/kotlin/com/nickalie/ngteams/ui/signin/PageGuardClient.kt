package com.nickalie.ngteams.ui.signin

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.net.http.SslError
import android.webkit.RenderProcessGoneDetail
import android.webkit.SslErrorHandler
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import com.nickalie.ngteams.core.ffi.MicrosoftSignInInterface
import com.nickalie.ngteams.core.ffi.PageVerdict
import java.io.ByteArrayInputStream

/** The words of the desktop when the page's web process ends. */
const val WEB_PROCESS_ENDED = "the page's web process ended"

/** The reason of a page that did not load because its certificate is not trusted. */
const val UNTRUSTED_CERTIFICATE = "its certificate isn't trusted"

private const val FORBIDDEN = 403

/** The empty 403 that a refused request gets. */
fun refusedResponse(): WebResourceResponse =
    WebResourceResponse("text/plain", "utf-8", FORBIDDEN, "Forbidden", emptyMap(), ByteArrayInputStream(ByteArray(0)))

/**
 * The guard of the sign-in page in the WebView: the facade decides each request and each navigation
 * ([MicrosoftSignInInterface.decide], the desktop's rules, each decision logged). A refused request gets an empty 403
 * and a refused navigation does not start. The WebView follows a subresource's redirect without a second request
 * here: only the host gate bounds those hops (`docs/backlog/android-sign-in-guard-redirects.md`). The redirect is
 * caught before it loads: [onEnd] closes the window. [onStatus] gets the line over the page: an error of the main
 * frame, or that the page shows.
 */
class PageGuardClient(
    private val signIn: MicrosoftSignInInterface,
    private val onEnd: () -> Unit,
    private val onStatus: (PageStatus) -> Unit,
) : WebViewClient() {
    /** The URL of the main frame's latest request: a refused certificate of it means the page did not load. */
    @Volatile private var mainFrame: String? = null

    private fun decide(request: WebResourceRequest): PageVerdict {
        if (request.isForMainFrame) mainFrame = request.url.toString()
        val verdict = signIn.decide(request.method ?: "GET", request.url.toString(), request.isForMainFrame)
        if (verdict == PageVerdict.REDIRECT) onEnd()
        return verdict
    }

    override fun shouldOverrideUrlLoading(
        view: WebView,
        request: WebResourceRequest,
    ): Boolean = decide(request) != PageVerdict.ALLOW

    // on a thread of the WebView: the facade's decision is thread-safe, and onEnd posts to the main thread
    override fun shouldInterceptRequest(
        view: WebView,
        request: WebResourceRequest,
    ): WebResourceResponse? = if (decide(request) == PageVerdict.ALLOW) null else refusedResponse()

    /** The URL of the main frame whose load failed, until another page starts. */
    private var failed: String? = null

    override fun onPageStarted(
        view: WebView,
        url: String?,
        favicon: Bitmap?,
    ) {
        // the error page of a failed load starts and shows too: the failure stays until another page starts
        if (url != null && url == failed) return
        failed = null
        onStatus(PageStatus.Loading)
    }

    override fun onPageCommitVisible(
        view: WebView,
        url: String?,
    ) {
        if (failed == null) onStatus(PageStatus.Shown)
    }

    override fun onReceivedError(
        view: WebView,
        request: WebResourceRequest,
        error: WebResourceError,
    ) {
        notLoaded(request.isForMainFrame, request.url.toString(), error.description.toString())
    }

    /** A load failed: the page did not load when the failure was its main frame's. */
    internal fun notLoaded(
        mainFrame: Boolean,
        url: String,
        description: String,
    ) {
        if (!mainFrame) return
        failed = url
        onStatus(PageStatus.Failed(description))
    }

    // Microsoft's page goes on only over a certificate that the system trusts; the facade trusts no other one, except
    // the made-up Entra's in the test-support library of the qa build
    @SuppressLint("WebViewClientOnReceivedSslError")
    override fun onReceivedSslError(
        view: WebView,
        handler: SslErrorHandler,
        error: SslError,
    ) {
        val der = error.certificate.x509Certificate?.encoded
        if (der != null && signIn.trustsCertificate(der)) {
            handler.proceed()
            return
        }
        handler.cancel()
        // the WebView reports no load error after a cancel
        refused(error.url)
    }

    /** The certificate of [url] was refused: the page did not load when [url] is its main frame's. */
    internal fun refused(url: String?) {
        notLoaded(url != null && url == mainFrame, url.orEmpty(), UNTRUSTED_CERTIFICATE)
    }

    override fun onRenderProcessGone(
        view: WebView,
        detail: RenderProcessGoneDetail?,
    ): Boolean {
        signIn.fail(WEB_PROCESS_ENDED)
        onEnd()
        return true
    }
}
