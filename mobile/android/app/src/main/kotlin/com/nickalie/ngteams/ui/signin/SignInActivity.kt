package com.nickalie.ngteams.ui.signin

import android.annotation.SuppressLint
import android.os.Bundle
import android.view.View
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.PermissionRequest
import android.webkit.ServiceWorkerClient
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebStorage
import android.webkit.WebView
import androidx.activity.ComponentActivity
import androidx.activity.addCallback
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.viewinterop.AndroidView
import androidx.webkit.ProfileStore
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.ServiceWorkerClientCompat
import androidx.webkit.ServiceWorkerControllerCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.nickalie.ngteams.FacadeTheme
import com.nickalie.ngteams.core.ffi.SignInPage
import com.nickalie.ngteams.startFacade
import java.util.UUID

/** The prefix of the WebView profiles of the sign-ins: each sign-in has one, deleted after it. */
private const val PROFILE_PREFIX = "ngteams-sign-in-"

/** What the facade is told when the system's WebView cannot keep the page in the host gate. */
private const val NO_PROXY = "this phone's WebView can't route the sign-in page through its host gate"

/** What the facade is told when the system's WebView cannot run the page script before the page's own scripts. */
private const val NO_PAGE_SCRIPT = "this phone's WebView can't lock the sign-in page before its scripts run"

/**
 * The sign-in window of a Microsoft 365 sign-in (`crates/teams-mobile/src/microsoft.rs`): Microsoft's page in a
 * WebView, the only WebView of the app.
 *
 * - The page's network goes only through the facade's host gate: the WebView's proxy while a sign-in page shows, with
 *   no implicit bypass (loopback goes through the gate too). Without the proxy feature, the sign-in fails.
 * - Before the page's own scripts, each frame runs the facade's page script (the desktop's), which removes WebRTC,
 *   WebSockets and workers: they go past the proxy or the guard. Without that feature, the sign-in fails.
 * - [PageGuardClient] guards the page's requests and navigations and catches the redirect.
 * - Off: JavaScript interfaces, file and content access, other windows, downloads, geolocation, every permission
 *   request (no camera or microphone), and service workers.
 * - An ephemeral session: a WebView profile of its own for each sign-in, deleted after it; without profiles, the
 *   cookies and web storage are cleared before and after.
 *
 * The close button and the back gesture close the page: the sign-in stores nothing. Only a finish ends the sign-in: a
 * rotation or a change of theme keeps the page (`configChanges`), and another recreation loads it again.
 */
class SignInActivity : ComponentActivity() {
    private var id: String? = null
    private var open: OpenPage? = null
    private var web: WebView? = null
    private var profile: String? = null
    private var proxied = false
    private var status: PageStatus by mutableStateOf(PageStatus.Loading)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        id = intent.getStringExtra(EXTRA_PAGE)
        val page = SignInPages.get(id)
        if (page == null) {
            finish()
            return
        }
        open = page
        val missing = missingFeature()
        if (missing != null) {
            page.signIn.fail(missing)
            finish()
            return
        }
        enableEdgeToEdge()
        onBackPressedDispatcher.addCallback(this) { finish() }
        val view = guardedView(page)
        web = view
        val mobile = startFacade(this)
        setContent {
            FacadeTheme(mobile::activeTheme) {
                MicrosoftPageScreen(status, onClose = ::finish) { AndroidView(factory = { view }) }
            }
        }
        routeThroughGate(view, page.page)
    }

    private fun missingFeature(): String? =
        when {
            !WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE) -> NO_PROXY
            !WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT) -> NO_PAGE_SCRIPT
            else -> null
        }

    private fun routeThroughGate(
        view: WebView,
        page: SignInPage,
    ) {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) return
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) return
        WebViewCompat.addDocumentStartJavaScript(view, page.script, setOf("*"))
        val config =
            ProxyConfig
                .Builder()
                .addProxyRule(page.proxy)
                .removeImplicitRules()
                .build()
        ProxyController.getInstance().setProxyOverride(config, mainExecutor) {
            proxied = true
            if (!isFinishing) view.loadUrl(page.authorize)
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun guardedView(page: OpenPage): WebView {
        clearLeftProfiles()
        val view = WebView(this)
        if (WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
            val name = PROFILE_PREFIX + UUID.randomUUID()
            val own = ProfileStore.getInstance().getOrCreateProfile(name)
            WebViewCompat.setProfile(view, name)
            profile = name
            own.serviceWorkerController.setServiceWorkerClient(NoServiceWorkers)
        } else {
            clearSessions()
            if (WebViewFeature.isFeatureSupported(WebViewFeature.SERVICE_WORKER_BASIC_USAGE)) {
                ServiceWorkerControllerCompat.getInstance().setServiceWorkerClient(NoServiceWorkersCompat)
            }
        }
        view.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            setSupportMultipleWindows(false)
            javaScriptCanOpenWindowsAutomatically = false
            setGeolocationEnabled(false)
            mediaPlaybackRequiresUserGesture = true
        }
        val fill = ViewGroup.LayoutParams.MATCH_PARENT
        view.layoutParams = ViewGroup.LayoutParams(fill, fill)
        // a WebView with no frame of a page blanks the whole window on some GPUs (the emulator's): no title, no close
        view.visibility = View.INVISIBLE
        view.webViewClient = PageGuardClient(page.signIn, onEnd = { runOnUiThread(::finish) }, onStatus = ::show)
        view.webChromeClient = Refusals
        view.setDownloadListener { _, _, _, _, _ -> }
        return view
    }

    /** Shows [shown] over the page. The page shows only after it drew a frame, and not after it did not load. */
    private fun show(shown: PageStatus) {
        runOnUiThread {
            status = shown
            when (shown) {
                PageStatus.Shown -> web?.visibility = View.VISIBLE
                is PageStatus.Failed -> web?.visibility = View.INVISIBLE
                PageStatus.Loading -> Unit
            }
        }
    }

    override fun onDestroy() {
        web?.let { view ->
            view.stopLoading()
            (view.parent as? ViewGroup)?.removeView(view)
            view.destroy()
        }
        web = null
        if (isFinishing) endSignIn()
        val name = profile
        if (name != null) {
            // after the WebView went: a profile in use cannot go
            window.decorView.post {
                if (WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                    runCatching { ProfileStore.getInstance().deleteProfile(name) }
                }
            }
        } else if (open != null) {
            clearSessions()
        }
        super.onDestroy()
    }

    private fun endSignIn() {
        // a sign-in that the redirect or a failure already answered keeps that answer
        open?.signIn?.closePage()
        SignInPages.remove(id)
        // the override is the process's: a newer sign-in's page may already use it
        if (proxied && SignInPages.none() && WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) {
            ProxyController.getInstance().clearProxyOverride(mainExecutor) {}
        }
    }

    /** The profiles that a sign-in of an ended process left. */
    private fun clearLeftProfiles() {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) return
        val store = ProfileStore.getInstance()
        for (name in store.allProfileNames.filter { it.startsWith(PROFILE_PREFIX) }) {
            runCatching { store.deleteProfile(name) }
        }
    }

    private fun clearSessions() {
        CookieManager.getInstance().removeAllCookies(null)
        WebStorage.getInstance().deleteAllData()
    }
}

/** Refuses what a page asks of the app: every permission, geolocation and other windows. */
private object Refusals : WebChromeClient() {
    override fun onPermissionRequest(request: PermissionRequest) {
        request.deny()
    }

    override fun onGeolocationPermissionsShowPrompt(
        origin: String?,
        callback: GeolocationPermissions.Callback,
    ) {
        callback.invoke(origin, false, false)
    }
}

/** Service workers get nothing from the network. */
private object NoServiceWorkers : ServiceWorkerClient() {
    override fun shouldInterceptRequest(request: WebResourceRequest): WebResourceResponse = refusedResponse()
}

private object NoServiceWorkersCompat : ServiceWorkerClientCompat() {
    override fun shouldInterceptRequest(request: WebResourceRequest): WebResourceResponse = refusedResponse()
}
