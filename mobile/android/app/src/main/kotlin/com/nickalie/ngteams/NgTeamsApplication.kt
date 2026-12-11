package com.nickalie.ngteams

import android.app.Application
import com.nickalie.ngteams.core.ffi.testSupport

/**
 * The process of the app. It loads the Rust library before the first call of the bindings: JNA loads it with dlopen,
 * which does not call `JNI_OnLoad`, and without that call the TLS verifier of the platform has no context and fails
 * at its first check. Only the qa build runs on the test-support library.
 */
class NgTeamsApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        System.loadLibrary("teams_mobile")
        // a test-support library can sign in at a made-up Entra: only the qa build of the e2e tests takes one
        check(BuildConfig.BUILD_TYPE == "qa" || !testSupport()) { "this app was built with the test-support library" }
    }
}
