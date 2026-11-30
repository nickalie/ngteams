package com.nickalie.ngteams.update

import kotlinx.coroutines.flow.StateFlow

/** Where an update of the app is. */
sealed interface UpdateState {
    /** No check ran, or the installed app is the newest. */
    data object Idle : UpdateState

    /** A newer release [version] is ready to download. */
    data class Available(
        val version: String,
    ) : UpdateState

    /** The download and the checks of [version] run, or the platform installer has it. */
    data class Working(
        val version: String,
    ) : UpdateState

    /** The platform installer waits for the user to confirm the install of [version]. */
    data class Confirm(
        val version: String,
    ) : UpdateState

    /** The update to [version] stopped for [reason]. */
    data class Failed(
        val version: String,
        val reason: String,
    ) : UpdateState
}

/** The self-update of the app. Only the `github` build has one: Google Play updates the `play` build. */
interface AppUpdate {
    val state: StateFlow<UpdateState>

    /** Looks for a newer release one time for each process. */
    fun check()

    /** Downloads the available release, checks it and gives it to the platform installer. */
    fun install()

    /** Shows the confirmation of the platform installer again. */
    fun confirm()

    /** Closes the offer or the failure until the next start of the app; cancels a waiting confirmation. */
    fun dismiss()
}
