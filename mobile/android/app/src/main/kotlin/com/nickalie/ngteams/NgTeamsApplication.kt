package com.nickalie.ngteams

import android.app.Application

/**
 * The process of the app. It loads the Rust library before the first call of the bindings: JNA loads it with dlopen,
 * which does not call `JNI_OnLoad`, and without that call the TLS verifier of the platform has no context and fails
 * at its first check.
 */
class NgTeamsApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        System.loadLibrary("teams_mobile")
    }
}
